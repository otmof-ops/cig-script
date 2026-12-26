#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""check_board.py: the board made a second time, without a line of board.py.

    check_board.py --rows FILE_OR_FOLDER... --out DIR [--holdout FILE] [--gaps FILE] [--least N]
    check_board.py --rows ... --against DIR      (exit 1 where DIR's three files are not these bytes)

It reads the same rows and writes the same three files (data/field/board.csv, docs/field/BOARD.md,
docs/field/GAPS.md) from SPEC.md part B alone. It imports nothing of the field's other scripts, takes its
medians, its settled rounds and its rank test another way (the rank counts are the coefficients of a
Gaussian binomial, with a naive count of every order beside it in the tests), and writes its CSV by hand.
`field.py board` holds board.py's files to these byte for byte: where they differ, one of the two is wrong.
"""

import argparse
import glob
import itertools
import json
import os
import statistics
import sys
import tomllib

# (key, title, unit, rule) in the board's order
TABLE = (
    ("warmed", "time, warmed", "ns", "gate"), ("first", "time, first run", "ns", "gate"),
    ("second", "time, second run", "ns", "startup"), ("peak", "peak memory", "kB", "gate"),
    ("energy", "energy", "uJ", "gate"), ("size_left", "size a run leaves", "bytes", "exact"),
    ("size_program", "size, built program", "bytes", "shown"), ("build_time", "compiling, time", "ns", "gate"),
    ("build_peak", "compiling, memory", "kB", "gate"), ("instructions", "instructions", "count", "shown"),
    ("cycles", "cycles", "count", "shown"), ("cache_misses", "cache misses", "count", "shown"),
    ("branch_misses", "branch misses", "count", "shown"), ("minor_faults", "minor page faults", "count", "shown"),
    ("major_faults", "major page faults", "count", "shown"), ("size_runtime", "size, runtime", "bytes", "exact"),
    ("size_install", "size, install", "bytes", "exact"),
)
KEYS = [t[0] for t in TABLE]
WHOLE = ("size_runtime", "size_install")            # the dimensions without a program
COUNTED = ("instructions", "cycles", "cache_misses", "branch_misses")
CLASSES = ("flat", "warm-up", "slowdown", "never settled")
HEADER = ("machine,suite,program,set,where,dimension,unit,language,mode,tier,version,n,median,p95,classes,judged,"
          "best_language,best_mode,best_median,ratio,chance_behind,chance_ahead,verdict,rounds,date,dry")


# ---- numbers -------------------------------------------------------------------

def mid(numbers):
    """SPEC.md B3: the middle value, or the two middle values' mean, rounded down."""
    return (statistics.median_low(numbers) + statistics.median_high(numbers)) // 2


def high(numbers):
    """SPEC.md B3: the value at the nearest rank of 95%."""
    rank = -(-95 * len(numbers) // 100)
    return sorted(numbers)[rank - 1]


def settled(rounds):
    """SPEC.md B4, steps 1 to 7: (class, value, coarse)."""
    count = len(rounds)
    step = 1000000
    while step > 1 and any(r % step for r in rounds):
        step //= 10
    if count < 5:
        value = mid(rounds)
        return "flat", value, value == 0 or 100 * step > value
    smooth = []
    for at in range(count):
        low = min(max(at - 1, 0), count - 3)
        smooth.append(sorted(rounds[low:low + 3])[1])
    q = max(5, count // 4)
    tail = rounds[-q:]
    m = mid(tail)
    band = max(m // 100, 3 * mid([abs(r - m) for r in tail]), step)
    off = [at for at in range(count) if abs(smooth[at] - m) > band]      # the rounds that do not agree
    start = off[-1] + 1 if off else 0                                    # the first round after the last of them
    if start == 0:
        cls = "flat"
    elif start > count - q:
        cls = "never settled"
    else:
        before = mid(smooth[:start])
        cls = "flat" if before == m else "warm-up" if before > m else "slowdown"
    value = mid(rounds[-(count // 2):]) if cls == "never settled" else mid(rounds[start:])
    return cls, value, value == 0 or 100 * step > value


def gaussian(n, m):
    """The coefficients of the Gaussian binomial [n + m choose n]: place k is the number of orders of n
    and m values with k pairs. Made as the product of (1 - q^(m+i)) / (1 - q^i), i = 1..n."""
    size = n * m + 1
    poly = [1] + [0] * (size - 1)
    for i in range(1, n + 1):
        top = m + i
        for k in range(size - 1, top - 1, -1):      # times (1 - q^top)
            poly[k] -= poly[k - top]
        for k in range(i, size):                    # over (1 - q^i)
            poly[k] += poly[k - i]
    return poly


def rank_chance(first, second):
    """SPEC.md B5: (tail, total)."""
    twice = 0
    for a, b in itertools.product(first, second):
        twice += (b > a) * 2 + (b == a)
    counts = gaussian(len(first), len(second))
    return sum(counts[twice // 2:]), sum(counts)


def places(top, bottom, digits):
    """top / bottom to `digits` places, a half rounded up, with whole numbers only."""
    scale = 10 ** digits
    n = (2 * scale * top + bottom) // (2 * bottom)
    return f"{n // scale}.{str(n % scale).zfill(digits)}"


def verdict_of(ours, best, exact, least):
    if exact:
        c, b = mid(ours), mid(best)
        return ("level" if c == b else "ahead" if c < b else "behind"), "", ""
    if min(len(ours), len(best)) < least:
        return "too few", "", ""
    tail_b, total_b = rank_chance([101 * v for v in best], [100 * v for v in ours])
    tail_a, total_a = rank_chance(ours, best)
    if 200 * tail_b < total_b and mid(ours) > mid(best):
        word = "behind"
    elif 200 * tail_a < total_a:
        word = "ahead"
    else:
        word = "level"
    return word, places(tail_b, total_b, 6), places(tail_a, total_a, 6)


# ---- reading -------------------------------------------------------------------

def read_rows(paths):
    names = []
    for path in paths:
        names += glob.glob(os.path.join(path, "*.jsonl")) if os.path.isdir(path) else [path]
    rows = []
    for name in sorted(names):
        with open(name, encoding="utf-8") as f:
            for line in f:
                if line.strip():
                    rows.append(json.loads(line))
    return rows


def read_toml(path, table):
    if not path or not os.path.exists(path):
        return []
    with open(path, "rb") as f:
        return tomllib.load(f).get(table, [])


def gather(rows):
    """Everything the three files are made of, by (machine, suite, program) -> (language, mode) -> dimension."""
    born = {}
    for r in rows:
        born[r["session"]] = min(born.get(r["session"], r["at"]), r["at"])
    pick = {}           # (machine, suite, program) -> the newest session that timed it
    for r in rows:
        if r["part"] == "time":
            spot = (r["machine"], r["suite"], r["program"])
            if spot not in pick or (born[r["session"]], r["session"]) > (born[pick[spot]], pick[spot]):
                pick[spot] = r["session"]
    whole = {}          # machine -> its newest measuring session
    for (machine, _, _), session in pick.items():
        if machine not in whole or born[session] >= born[whole[machine]]:
            if machine not in whole or born[session] > born[whole[machine]] or session > whole[machine]:
                whole[machine] = session
    data = {"got": {}, "side": {}, "kind": {}, "extra": {}, "day": {}, "starts": {}, "asked": {}, "coarse": set(),
            "unread": set(), "conditions": {}, "floor": {}, "dry": set(), "rows": rows}

    def put(r, dim, value):
        if value is None:
            return
        spot = (r["machine"], r.get("suite", "-"), r.get("program", "-"))
        data["got"].setdefault(spot, {}).setdefault((r["language"], r["mode"]), {}).setdefault(dim, []).append(value)
        data["day"][spot] = max(data["day"].get(spot, ""), r["at"][:10])

    final = {}          # the last attempt of each pass's rounds start
    for r in rows:
        machine, part = r["machine"], r["part"]
        if r.get("dry"):
            data["dry"].update(r.get("why_dry", "").split("; "))
        if part == "conditions":
            old = data["conditions"].get(machine)
            if old is None or born[r["session"]] >= born[old["session"]]:
                data["conditions"][machine] = r
        if part == "floor":
            data["floor"].setdefault(r["session"], []).append(r)
        if "language" in r:
            data["side"][(machine, r["language"], r["mode"])] = r
        if "suite" in r and part in ("time", "build", "check"):
            data["kind"][(machine, r["suite"], r["program"])] = r.get("kind", "")
            data["extra"][(machine, r["suite"], r["program"])] = bool(r.get("extra"))
        if part == "size":
            if whole.get(machine) == r["session"]:
                put(r, "size_runtime", r.get("runtime_bytes"))
                put(r, "size_install", r.get("install_bytes"))
            continue
        if r.get("status") != "ok" or "suite" not in r:
            continue
        spot = (machine, r["suite"], r["program"])
        if pick.get(spot) != r["session"]:
            continue
        if part == "build":
            put(r, "build_time", r.get("wall_ns"))
            put(r, "build_peak", r.get("peak_kb"))
            data["got"].setdefault(spot, {}).setdefault((r["language"], r["mode"]), {})["size_program"] = [r["bytes"]]
        elif part == "time":
            for what in ("counters", "energy"):
                if r.get(what) == "not readable":
                    data["unread"].add((machine, what))
            if r["reading"] == "first":
                put(r, "first", r["wall_ns"])
                put(r, "peak", r["peak_kb"])
                put(r, "energy", r.get("energy_uj"))
                for dim in COUNTED + ("minor_faults", "major_faults"):
                    put(r, dim, r.get(dim))
            elif r["reading"] == "second":
                put(r, "second", r["wall_ns"])
                put(r, "size_left", r.get("home_bytes"))
            elif r["reading"] == "rounds":
                key = (spot, r["language"], r["mode"], r["pass"])
                if key not in final or final[key]["attempt"] < r["attempt"]:
                    final[key] = r
    for key in sorted(final, key=lambda k: (k[0], k[1], k[2], k[3])):
        r = final[key]
        cls, value, coarse = settled(r["rounds_ns"])
        side = key[:3]
        data["starts"].setdefault(side, []).append(cls)
        data["asked"][side] = max(data["asked"].get(side, 0), r["rounds_asked"])
        if coarse:
            data["coarse"].add(side)
        put(r, "warmed", value)
    return data


def lowest(data, spot, dim, tier):
    """The side of `tier` with the lowest median on this spot and dimension, as (median, language, mode)."""
    candidates = [(mid(dims[dim]), language, mode) for (language, mode), dims in data["got"].get(spot, {}).items()
                  if dim in dims and data["side"][(spot[0], language, mode)].get("tier") == tier]
    return min(candidates) if candidates else None


def cells_of(data, least):
    """cig's cells: (spot, language, mode, dim) -> dict."""
    cells = {}
    for (machine, language, mode), side in data["side"].items():
        if side.get("tier") != "ours":
            continue
        for spot in data["got"]:
            if spot[0] != machine:
                continue
            for dim, _, _, rule in TABLE:
                if (dim in WHOLE) != (spot[1] == "-"):
                    continue
                mine = data["got"][spot].get((language, mode), {}).get(dim, [])
                best = lowest(data, spot, dim, side["bar"])
                asked = side.get("judged")
                judged = rule != "shown" and not (rule == "startup" and data["kind"].get(spot) != "startup") \
                    and (asked == "all" or (isinstance(asked, list) and dim in asked))
                cell = {"judged": judged, "best": best, "ratio": "", "behind": "", "ahead": ""}
                if mine and best and best[0] > 0:
                    cell["ratio"] = places(mid(mine), best[0], 3)
                if not mine:
                    what = "energy" if dim == "energy" else "counters" if dim in COUNTED else None
                    cell["verdict"] = "not readable" if (machine, what) in data["unread"] else "no reading"
                elif not judged:
                    cell["verdict"] = "shown"
                elif best is None:
                    cell["verdict"] = "alone"
                elif dim == "warmed" and ((spot, language, mode) in data["coarse"] or (spot, best[1], best[2]) in data["coarse"]):
                    cell["verdict"] = "coarse clock"
                else:
                    theirs = data["got"][spot][(best[1], best[2])][dim]
                    needed = 5 if dim in ("build_time", "build_peak") and least > 5 else least   # builds are few
                    cell["verdict"], cell["behind"], cell["ahead"] = verdict_of(mine, theirs, rule == "exact", needed)
                cells[(spot, language, mode, dim)] = cell
    return cells


# ---- writing -------------------------------------------------------------------

def quoted(value):
    text = str(value)
    return '"' + text.replace('"', '""') + '"' if any(c in text for c in ',"\n\r') else text


def class_count(data, side):
    starts = data["starts"].get(side, [])
    return ", ".join(f"{starts.count(c)} {c}" for c in CLASSES if c in starts)


def which_set(held, suite, program):
    if suite == "-":
        return "-"
    return "holdout" if f"{suite}/{program}" in held else "tuning"


def csv_text(data, cells, held):
    every = {(spot, language, mode, dim) for spot, sides in data["got"].items()
             for (language, mode), dims in sides.items() for dim in dims} | set(cells)
    lines = [HEADER]
    for spot, language, mode, dim in sorted(every, key=lambda k: (k[0], KEYS.index(k[3]), k[1], k[2])):
        machine, suite, program = spot
        values = data["got"].get(spot, {}).get((language, mode), {}).get(dim, [])
        side = data["side"][(machine, language, mode)]
        fields = [machine, suite, program, which_set(held, suite, program),
                  "-" if suite == "-" else ("extra" if data["extra"].get(spot) else "repository"),
                  dim, TABLE[KEYS.index(dim)][2], language, mode, side.get("tier") or "", side.get("version") or "",
                  len(values), mid(values) if values else "", high(values) if values else "",
                  class_count(data, (spot, language, mode)) if dim == "warmed" else ""]
        cell = cells.get((spot, language, mode, dim))
        if cell:
            best = cell["best"] or ("", "", "")
            fields += ["yes" if cell["judged"] else "no", best[1], best[2], best[0], cell["ratio"], cell["behind"],
                       cell["ahead"], cell["verdict"]]
        else:
            fields += [""] * 8
        fields += [data["asked"].get((spot, language, mode), "") if dim == "warmed" else "", data["day"].get(spot, ""),
                   "yes" if side.get("dry") or data["dry"] else "no"]
        lines.append(",".join(quoted(f) for f in fields))
    return "\n".join(lines) + "\n"


def marks(data, spot, language, mode, dim):
    if dim != "warmed":
        return ""
    starts = data["starts"].get((spot, language, mode), [])
    return " ~" * ("never settled" in starts) + " v" * ("slowdown" in starts)


def top_lines(data, title):
    lines = []
    if data["dry"]:
        why = "; ".join(w for w in sorted(data["dry"]) if w) or "asked for"
        lines += [f"**Dry run, times mean nothing:** {why}.", ""]
    return lines + [f"# {title}", ""]


def label(data, held, spot):
    text = f"{spot[1]}/{spot[2]}"
    if text in held:
        text += " (h)"
    if data["extra"].get(spot):
        text += " +"
    return text


def title_of(dim):
    return TABLE[KEYS.index(dim)][1]


def board_text(data, cells, held, least):
    out = top_lines(data, "The board")
    out.append("Each cell is cig's median over the median of the best side of its tier, that side, and the verdict "
               "(`bench/field/SPEC.md`, B5). Under 1.000 cig's is the smaller. `(h)` is the hold-out set, `+` a program "
               "that is not in the repository, `~` a start that never settled, `v` one that slowed down. "
               "Every number of every side is in `data/field/board.csv`.")
    out.append("")
    machines = sorted({spot[0] for spot in data["got"]})
    for machine in machines:
        out += [f"## {machine}", ""]
        c = data["conditions"].get(machine)
        if c:
            timed = [r for r in data["rows"] if r["part"] == "time" and r["session"] == c["session"]]
            loads = sorted(r["load"] for r in timed) or [0]
            profiles = sorted({r["profile"] or "none" for r in timed})
            unread = lambda what: "not readable" if (machine, what) in data["unread"] else "read"
            text = (f"Processor: {c.get('cpu') or 'not named'}; kernel {c['kernel']}; pinned to core {c['core']} ({c['core_kind']}). "
                    f"Passes: {max([r['pass'] for r in timed] or [0])}; rounds asked: {c['rounds']}; size: {c['size']}; "
                    f"a verdict needs {least} values a side. "
                    f"Power profile: {', '.join(profiles)}; load average from {loads[0]:.2f} to {loads[-1]:.2f}; "
                    f"network: {c['network']}; clock source: {c['clocksource']}; addresses randomized: "
                    + ("yes" if c.get("aslr") == "2" else f"no ({c.get('aslr')})") + ". "
                    f"Hardware counters: {unread('counters')}; energy: {unread('energy')}.")
            floors = data["floor"].get(c["session"], [])
            if floors:
                text += (" The launcher's own share, in every reading and subtracted from none: "
                         f"{mid([r['wall_ns'] for r in floors])} ns and {mid([r['peak_kb'] for r in floors])} kB (median of {len(floors)}).")
            out += [text, ""]
        ours = sorted((language, mode) for (m, language, mode), side in data["side"].items()
                      if m == machine and side.get("tier") == "ours")
        spots = sorted(spot for spot in data["got"] if spot[0] == machine and spot[1] != "-")
        for bar in sorted({data["side"][(machine, *o)]["bar"] for o in ours}):
            mine = [o for o in ours if data["side"][(machine, *o)]["bar"] == bar]
            columns = []
            for dim in KEYS:
                for language, mode in mine:
                    if any(cells.get((spot, language, mode, dim), {}).get("judged") for spot in spots):
                        columns.append((language, mode, dim))
            names = sorted({data["side"][(machine, *o)].get("name") or o[0] for o in mine})
            out += [f"### {', '.join(names)} against the {bar} tier", ""]
            if not columns:
                out += ["No judged cell has a reading.", ""]
                continue
            heads = []
            for language, mode, dim in columns:
                described = min((k, side) for k, side in data["side"].items() if k[1:] == (language, mode))[1]
                compiled = dim == "warmed" and mode == "compiled" and described.get("judged") != "all"
                heads.append(f"{'time, compiled' if compiled else title_of(dim)} (`{language} {mode}`)")
            out.append("| program | " + " | ".join(heads) + " |")
            out.append("|---|" + "---|" * len(columns))
            for spot in spots:
                texts = []
                for language, mode, dim in columns:
                    cell = cells.get((spot, language, mode, dim))
                    if cell is None:
                        texts.append("")
                        continue
                    words = [cell["ratio"]] if cell["ratio"] else []
                    if cell["best"]:
                        words += [cell["best"][1], cell["best"][2]]
                    words.append("**behind**" if cell["verdict"] == "behind" else cell["verdict"])
                    texts.append(" ".join(words) + marks(data, spot, language, mode, dim))
                out.append(f"| {label(data, held, spot)} | " + " | ".join(texts) + " |")
            out.append("")
            for word, name in (("Tuning set", "tuning"), ("Hold-out set", "holdout")):
                tally = {"ahead": 0, "level": 0, "behind": 0, "other": 0}
                for spot in spots:
                    if which_set(held, spot[1], spot[2]) != name:
                        continue
                    for language, mode, dim in columns:
                        cell = cells.get((spot, language, mode, dim))
                        if cell and cell["judged"]:
                            tally[cell["verdict"] if cell["verdict"] in tally else "other"] += 1
                out.append(f"{word}: {sum(tally.values())} cells: {tally['ahead']} ahead, {tally['level']} level, "
                           f"{tally['behind']} behind, {tally['other']} not judged.")
            out.append("")
        whole = sorted((k for k in cells if k[0][0] == machine and k[0][1] == "-"), key=lambda k: (k[1], k[2], KEYS.index(k[3])))
        if whole:
            out += ["### Size on disk, without a program", "", "| side | dimension | bytes | best of the tier | ratio | verdict |",
                    "|---|---|---|---|---|---|"]
            for spot, language, mode, dim in whole:
                cell = cells[(spot, language, mode, dim)]
                values = data["got"][spot].get((language, mode), {}).get(dim, [])
                best = f"{cell['best'][1]} {cell['best'][2]}: {cell['best'][0]}" if cell["best"] else ""
                out.append(f"| {language} {mode} | {title_of(dim)} | {mid(values) if values else ''} | {best} | {cell['ratio']} | {cell['verdict']} |")
            out.append("")
        shown = sorted((k for k, cell in cells.items() if k[0][0] == machine and k[0][1] != "-" and cell["verdict"] == "shown"
                        and TABLE[KEYS.index(k[3])][2] != "count"), key=lambda k: (k[0], k[1], k[2], KEYS.index(k[3])))
        if shown:
            out += ["### Shown, not judged", "", "Counters and page faults are in `board.csv` alone.", "",
                    "| program | side | dimension | median | p95 | best of the tier | ratio |", "|---|---|---|---|---|---|---|"]
            for spot, language, mode, dim in shown:
                cell = cells[(spot, language, mode, dim)]
                values = data["got"][spot][(language, mode)][dim]
                best = f"{cell['best'][1]} {cell['best'][2]}: {cell['best'][0]}" if cell["best"] else ""
                out.append(f"| {label(data, held, spot)} | {language} {mode} | {title_of(dim)}{marks(data, spot, language, mode, dim)} | "
                           f"{mid(values)} | {high(values)} | {best} | {cell['ratio']} |")
            out.append("")
    out += ["## Every machine", "", "A cell is closed only where it is level or ahead on every machine.", "",
            "| side | program | dimension | " + " | ".join(machines) + " | closed |", "|---|---|---|" + "---|" * (len(machines) + 1)]
    judged = {(language, mode, spot[1], spot[2], dim) for (spot, language, mode, dim), cell in cells.items() if cell["judged"]}
    for language, mode, suite, program, dim in sorted(judged, key=lambda k: (k[0], k[1], k[2], k[3], KEYS.index(k[4]))):
        verdicts = [cells.get(((m, suite, program), language, mode, dim), {"verdict": "no reading"})["verdict"] for m in machines]
        name = "-" if suite == "-" else f"{suite}/{program}" + (" (h)" if f"{suite}/{program}" in held else "")
        closed = "yes" if set(verdicts) <= {"level", "ahead"} else "no"
        out.append(f"| {language} {mode} | {name} | {title_of(dim)} | " + " | ".join(verdicts) + f" | {closed} |")
    return "\n".join(out) + "\n"


def gaps_text(data, cells, held, notes):
    out = top_lines(data, "The gaps")
    out += ["Every cell of the board that is behind, the largest first; then every cell that could not be judged; "
            "then every start that never settled. Made from the same rows as `BOARD.md`; the notes are `bench/field/gaps.toml`'s.",
            "", "## Behind", ""]
    flat = lambda k: (k[0][0], k[0][1], k[0][2], k[1], k[2], k[3])
    behind = [k for k, cell in cells.items() if cell["verdict"] == "behind"]
    behind.sort(key=lambda k: (-int(cells[k]["ratio"].replace(".", "") or 0), flat(k)))
    named = lambda spot: "-" if spot[1] == "-" else label(data, held, spot)
    if behind:
        out += ["| # | machine | side | program | dimension | ratio | the best side | chance | note |", "|---|---|---|---|---|---|---|---|---|"]
        for number, key in enumerate(behind, 1):
            spot, language, mode, dim = key
            cell = cells[key]
            gap = notes.get(f"{language} {mode}/{spot[1]}/{spot[2]}/{dim}", {})
            note = (("**at the edge** " if gap.get("edge") else "") + gap.get("note", "")).strip()
            out.append(f"| {number} | {spot[0]} | {language} {mode} | {named(spot)} | {title_of(dim)}{marks(data, spot, language, mode, dim)} | "
                       f"{cell['ratio']} | {cell['best'][1]} {cell['best'][2]} | {cell['behind']} | {note} |")
    else:
        out.append("No cell is behind.")
    out += ["", "## Not judged", ""]
    waiting = [k for k, cell in cells.items() if cell["judged"] and cell["verdict"] not in ("ahead", "level", "behind")]
    if waiting:
        out += ["| machine | side | program | dimension | why |", "|---|---|---|---|---|"]
        for spot, language, mode, dim in sorted(waiting, key=lambda k: (k[0][0], k[1], k[2], k[0][1], k[0][2], KEYS.index(k[3]))):
            out.append(f"| {spot[0]} | {language} {mode} | {named(spot)} | {title_of(dim)} | {cells[(spot, language, mode, dim)]['verdict']} |")
    else:
        out.append("Every judged cell has a verdict.")
    out += ["", "## Never settled", ""]
    never = sorted(side for side, starts in data["starts"].items() if "never settled" in starts)
    if never:
        out += ["| machine | side | program | starts |", "|---|---|---|---|"]
        for spot, language, mode in never:
            out.append(f"| {spot[0]} | {language} {mode} | {label(data, held, spot)} | {class_count(data, (spot, language, mode))} |")
    else:
        out.append("Every start settled.")
    out += ["", "## Not read yet", "",
            "Allocations and garbage collection, and the compiling a JIT does inside a run, have no reading "
            "(`bench/field/SPEC.md`, A5). Start-up is read once a suite of kind `startup` is there."]
    return "\n".join(out) + "\n"


def three(paths, holdout, gaps, least):
    """{relative path: text} of the three files."""
    rows = read_rows(paths)
    if not any(r["part"] == "time" for r in rows):
        raise SystemExit("check_board.py: the rows hold no measurement")
    data = gather(rows)
    held = {name for draw in read_toml(holdout, "draw") for name in draw["held"]}
    notes = {gap["cell"]: gap for gap in read_toml(gaps, "gap")}
    least = least or (5 if data["dry"] else 11)
    cells = cells_of(data, least)
    return {os.path.join("data", "field", "board.csv"): csv_text(data, cells, held),
            os.path.join("docs", "field", "BOARD.md"): board_text(data, cells, held, least),
            os.path.join("docs", "field", "GAPS.md"): gaps_text(data, cells, held, notes)}


def main(argv=None):
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rows", nargs="+", required=True)
    ap.add_argument("--out")
    ap.add_argument("--against")
    ap.add_argument("--holdout", default=os.path.join(here, "holdout.toml"))
    ap.add_argument("--gaps", default=os.path.join(here, "gaps.toml"))
    ap.add_argument("--least", type=int)
    a = ap.parse_args(argv)
    if not a.out and not a.against:
        ap.error("--out DIR or --against DIR")
    files = three(a.rows, a.holdout, a.gaps, a.least)
    status = 0
    for rel, text in files.items():
        if a.out:
            path = os.path.join(a.out, rel)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8", newline="") as f:
                f.write(text)
        if a.against:
            try:
                with open(os.path.join(a.against, rel), encoding="utf-8", newline="") as f:
                    theirs = f.read()
            except OSError:
                theirs = None
            if theirs != text:
                status = 1
                print(f"check_board.py: {rel} is not what the rows give")
    if a.against and status == 0:
        print("check_board.py: the three files are what the rows give, byte for byte")
    return status


if __name__ == "__main__":
    sys.exit(main())
