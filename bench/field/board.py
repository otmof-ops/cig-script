#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""board.py: board.csv, BOARD.md and GAPS.md from the rows measure.py wrote (issue #388, section 5).

    board.py --rows FILE_OR_FOLDER... --out DIR [--holdout FILE] [--gaps FILE] [--least N]

writes DIR/data/field/board.csv, DIR/docs/field/BOARD.md and DIR/docs/field/GAPS.md. SPEC.md part B is the
definition of every number; all of them are made with whole numbers. check_board.py makes the three files
again without this file's code, and `field.py board` holds the two to each other byte for byte.
"""

import argparse
import csv
import io
import json
import os
import sys
import tomllib

MARGIN = (101, 100)         # a best side 1% dearer than it was (decision 0012)
CHANCE = 200                # a difference is one when 200 * tail < total: under 0.5% a side
LEAST, LEAST_DRY = 11, 5
DRY = "Dry run, times mean nothing"
# key, the board's name, unit, how it is judged
DIMS = [
    ("warmed", "time, warmed", "ns", "gate"),
    ("first", "time, first run", "ns", "gate"),
    ("second", "time, second run", "ns", "startup"),
    ("peak", "peak memory", "kB", "gate"),
    ("energy", "energy", "uJ", "gate"),
    ("size_left", "size a run leaves", "bytes", "exact"),
    ("size_program", "size, built program", "bytes", "shown"),
    ("build_time", "compiling, time", "ns", "gate"),
    ("build_peak", "compiling, memory", "kB", "gate"),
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
           "ratio", "chance_behind", "chance_ahead", "verdict", "rounds", "date", "dry"]
SHORT = {"flat": "flat", "warm-up": "warm-up", "slowdown": "slowdown", "never settled": "never settled"}


# ---- the arithmetic (SPEC.md B3 to B5) ----------------------------------------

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


def chance(first, second):
    """(tail, total): of `total` equally likely orders, `tail` have the second side at least this much the larger."""
    pairs2 = sum(2 if b > a else 1 if b == a else 0 for a in first for b in second)
    counts = orders(len(first), len(second))
    return sum(counts[pairs2 // 2:]), sum(counts)


def thousandths(top, bottom):
    t = (2000 * top + bottom) // (2 * bottom)
    return f"{t // 1000}.{t % 1000:03d}"


def millionths(tail, total):
    t = (2000000 * tail + total) // (2 * total)
    return f"{t // 1000000}.{t % 1000000:06d}"


def judge(ours, best, rule, least):
    """(verdict, chance behind, chance ahead) of cig's values against the best side's."""
    if rule == "exact":
        c, b = median(ours), median(best)
        return ("ahead" if c < b else "level" if c == b else "behind"), "", ""
    if len(ours) < least or len(best) < least:
        return "too few", "", ""
    behind = chance([MARGIN[0] * b for b in best], [MARGIN[1] * c for c in ours])
    ahead = chance(ours, best)
    if CHANCE * behind[0] < behind[1] and median(ours) > median(best):
        verdict = "behind"
    elif CHANCE * ahead[0] < ahead[1]:
        verdict = "ahead"
    else:
        verdict = "level"
    return verdict, millionths(*behind), millionths(*ahead)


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
    """The names (`suite/program`) of the hold-out set."""
    if not path or not os.path.exists(path):
        return set()
    with open(path, "rb") as f:
        return {name for draw in tomllib.load(f).get("draw", []) for name in draw["held"]}


def notes(path):
    if not path or not os.path.exists(path):
        return {}
    with open(path, "rb") as f:
        return {gap["cell"]: gap for gap in tomllib.load(f).get("gap", [])}


class Board:
    def __init__(self, rows, held, gaps, least):
        self.rows, self.held, self.gaps = rows, held, gaps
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
        self.collect()
        self.cells = self.judge_all()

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
        timed = self.newest("time")         # a program's builds and sizes are its measuring session's
        sized = {machine: session for (machine, _, _), session in sorted(timed.items(), key=lambda kv: self.started[kv[1]])}
        last = {}                           # the last attempt of each pass's rounds start
        for r in self.rows:
            part, machine = r["part"], r["machine"]
            if part == "conditions":
                if machine not in self.conditions or self.started[r["session"]] >= self.started[self.conditions[machine]["session"]]:
                    self.conditions[machine] = r
            elif part == "floor":
                self.floors.setdefault(r["session"], []).append(r)
            if "language" in r:
                self.sides[(machine, r["language"], r["mode"])] = r
            if part in ("time", "build", "check") and "suite" in r:
                self.meta[(machine, r["suite"], r["program"])] = (r.get("kind", ""), bool(r.get("extra")))
            if part == "size" and sized.get(machine) == r["session"]:
                self.add(r, "size_runtime", r.get("runtime_bytes"))
                self.add(r, "size_install", r.get("install_bytes"))
            if r.get("status") != "ok":
                continue
            spot = (machine, r.get("suite"), r.get("program"))
            if part == "build" and timed.get(spot) == r["session"]:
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
                for dim in ("energy", "instructions", "cycles", "cache_misses", "branch_misses", "minor_faults", "major_faults"):
                    self.add(r, dim, r.get("energy_uj" if dim == "energy" else dim))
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
        """Whether the board judges this side of cig's on this dimension (SPEC.md A1, B3)."""
        asked = side.get("judged")
        if RULE[dim] == "shown" or (RULE[dim] == "startup" and kind != "startup"):
            return False
        return asked == "all" or (isinstance(asked, list) and dim in asked)

    def judge_all(self):
        """One cell for each of cig's sides, each program it was to run and each dimension."""
        cells = {}
        spots = sorted({key[:3] for key in self.values})
        for (machine, language, mode), side in sorted(self.sides.items()):
            if side.get("tier") != "ours":
                continue
            for spot in spots:
                if spot[0] != machine:
                    continue
                kind = self.meta.get(spot, ("", False))[0]
                for dim, _, _, rule in DIMS:
                    if (spot[1] == "-") != dim.startswith(("size_runtime", "size_install")):
                        continue
                    ours = self.values.get(spot + (language, mode, dim), [])
                    best = self.best(*spot, dim, side["bar"])
                    cell = {"judged": self.judged(side, dim, kind), "best": best, "ratio": "", "behind": "", "ahead": ""}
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
                        least = min(self.least, LEAST_DRY) if dim.startswith("build_") else self.least
                        cell["verdict"], cell["behind"], cell["ahead"] = judge(ours, theirs, how, least)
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
                        best[0] if best else "", cell["ratio"], cell["behind"], cell["ahead"], cell["verdict"]]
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

    def cell_text(self, key):
        cell = self.cells.get(key)
        if cell is None:
            return ""
        best = cell["best"]
        who = f" {best[1]} {best[2]}" if best else ""
        verdict = f"**{cell['verdict']}**" if cell["verdict"] == "behind" else cell["verdict"]
        return f"{cell['ratio']}{who} {verdict}{self.mark(key)}".strip()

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
        lines += ["Each cell is cig's median over the median of the best side of its tier, that side, and the verdict "
                  "(`bench/field/SPEC.md`, B5). Under 1.000 cig's is the smaller. `(h)` is the hold-out set, `+` a program "
                  "that is not in the repository, `~` a start that never settled, `v` one that slowed down. "
                  "Every number of every side is in `data/field/board.csv`.", ""]
        for machine in self.machines():
            lines += [f"## {machine}", ""]
            lines += self.conditions_md(machine)
            programs = sorted({key[1:3] for key in self.values if key[0] == machine and key[1] != "-"})
            for bar in sorted({self.sides[(machine, *o)]["bar"] for o in self.ours(machine)}):
                columns = [(language, mode, dim) for language, mode in self.ours(machine)
                           if self.sides[(machine, language, mode)]["bar"] == bar
                           for dim, _, _, _ in DIMS
                           if any(self.cells.get((machine, s, p, language, mode, dim), {}).get("judged") for s, p in programs)]
                columns.sort(key=lambda c: (ORDER[c[2]], c[0], c[1]))
                names = sorted({self.sides[(machine, *o)].get("name") or o[0] for o in self.ours(machine)
                                if self.sides[(machine, *o)]["bar"] == bar})
                lines += [f"### {', '.join(names)} against the {bar} tier", ""]
                if not columns:
                    lines += ["No judged cell has a reading.", ""]
                    continue
                lines.append("| program | " + " | ".join(self.column_name(c) for c in columns) + " |")
                lines.append("|---|" + "---|" * len(columns))
                for s, p in programs:
                    lines.append(f"| {self.program_name(machine, s, p)} | "
                                 + " | ".join(self.cell_text((machine, s, p, *c)) for c in columns) + " |")
                lines.append("")
                for which, word in (("tuning", "Tuning set"), ("holdout", "Hold-out set")):
                    got = [self.cells[(machine, s, p, *c)]["verdict"] for s, p in programs for c in columns
                           if self.set_of(s, p) == which and (machine, s, p, *c) in self.cells
                           and self.cells[(machine, s, p, *c)]["judged"]]
                    lines.append(f"{word}: {len(got)} cells: {got.count('ahead')} ahead, {got.count('level')} level, "
                                 f"{got.count('behind')} behind, {len(got) - sum(got.count(v) for v in ('ahead', 'level', 'behind'))} not judged.")
                lines.append("")
            lines += self.sizes_md(machine)
            lines += self.shown_md(machine)
        lines += self.closed_md()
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
        timed = [r for r in self.rows if r["part"] == "time" and r["session"] == c["session"]]
        loads = sorted(r["load"] for r in timed) or [0]
        profiles = sorted({r["profile"] or "none" for r in timed})
        floors = self.floors.get(c["session"], [])
        words = [f"Processor: {c.get('cpu') or 'not named'}; kernel {c['kernel']}; pinned to core {c['core']} ({c['core_kind']}).",
                 f"Passes: {max([r['pass'] for r in timed] or [0])}; rounds asked: {c['rounds']}; size: {c['size']}; "
                 f"a verdict needs {self.least} values a side.",
                 f"Power profile: {', '.join(profiles)}; load average from {loads[0]:.2f} to {loads[-1]:.2f}; network: {c['network']}; "
                 f"clock source: {c['clocksource']}; addresses randomized: {'yes' if c.get('aslr') == '2' else 'no (' + str(c.get('aslr')) + ')'}.",
                 f"Hardware counters: {self.unread.get((machine, 'counters'), 'read')}; energy: {self.unread.get((machine, 'energy'), 'read')}."]
        if floors:
            words.append(f"The launcher's own share, in every reading and subtracted from none: "
                         f"{median([r['wall_ns'] for r in floors])} ns and {median([r['peak_kb'] for r in floors])} kB (median of {len(floors)}).")
        return [" ".join(words), ""]

    def sizes_md(self, machine):
        keys = sorted(k for k in self.cells if k[0] == machine and k[1] == "-")
        if not keys:
            return []
        lines = ["### Size on disk, without a program", "", "| side | dimension | bytes | best of the tier | ratio | verdict |", "|---|---|---|---|---|---|"]
        for key in sorted(keys, key=lambda k: (k[3], k[4], ORDER[k[5]])):
            cell, values = self.cells[key], self.values.get(key, [])
            best = cell["best"]
            lines.append(f"| {key[3]} {key[4]} | {TITLE[key[5]]} | {median(values) if values else ''} | "
                         f"{f'{best[1]} {best[2]}: {best[0]}' if best else ''} | {cell['ratio']} | {cell['verdict']} |")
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
            lines.append(f"| {self.program_name(*key[:3])} | {key[3]} {key[4]} | {TITLE[key[5]]}{self.mark(key)} | {median(values)} | {p95(values)} | "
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

    def gaps_md(self):
        lines = self.head("The gaps")
        lines += ["Every cell of the board that is behind, the largest first; then every cell that could not be judged; "
                  "then every start that never settled. Made from the same rows as `BOARD.md`; the notes are `bench/field/gaps.toml`'s.", ""]
        behind = [k for k, cell in self.cells.items() if cell["verdict"] == "behind"]

        def size(key):
            cell = self.cells[key]
            return (-int(cell["ratio"].replace(".", "")) if cell["ratio"] else 0, key)

        lines += ["## Behind", ""]
        if behind:
            lines += ["| # | machine | side | program | dimension | ratio | the best side | chance | note |", "|---|---|---|---|---|---|---|---|---|"]
            for at, key in enumerate(sorted(behind, key=size), 1):
                cell = self.cells[key]
                gap = self.gaps.get(f"{key[3]} {key[4]}/{key[1]}/{key[2]}/{key[5]}", {})
                note = ("**at the edge** " if gap.get("edge") else "") + gap.get("note", "")
                name = "-" if key[1] == "-" else self.program_name(*key[:3])
                lines.append(f"| {at} | {key[0]} | {key[3]} {key[4]} | {name} | {TITLE[key[5]]}{self.mark(key)} | {cell['ratio']} | "
                             f"{cell['best'][1]} {cell['best'][2]} | {cell['behind']} | {note.strip()} |")
        else:
            lines.append("No cell is behind.")
        lines += ["", "## Not judged", ""]
        open_cells = [k for k, cell in self.cells.items() if cell["judged"] and cell["verdict"] not in ("ahead", "level", "behind")]
        if open_cells:
            lines += ["| machine | side | program | dimension | why |", "|---|---|---|---|---|"]
            for key in sorted(open_cells, key=lambda k: (k[0], k[3], k[4], k[1], k[2], ORDER[k[5]])):
                name = "-" if key[1] == "-" else self.program_name(*key[:3])
                lines.append(f"| {key[0]} | {key[3]} {key[4]} | {name} | {TITLE[key[5]]} | {self.cells[key]['verdict']} |")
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
                  "(`bench/field/SPEC.md`, A5). Start-up is read once a suite of kind `startup` is there."]
        return "\n".join(lines) + "\n"


def make(paths, out, holdout=None, gaps=None, least=None):
    """Writes the three files under `out` and returns their paths."""
    rows = load(paths)
    if not any(r["part"] == "time" for r in rows):
        raise SystemExit("board.py: the rows hold no measurement (run `field.py measure` first)")
    b = Board(rows, held_out(holdout), notes(gaps), least)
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
    ap.add_argument("--least", type=int)
    a = ap.parse_args(argv)
    for path in make(a.rows, a.out, a.holdout, a.gaps, a.least):
        print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
