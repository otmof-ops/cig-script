#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""check_board.py: the board made a second time, without a line of board.py.

    check_board.py --rows FILE_OR_FOLDER... --out DIR [--holdout FILE] [--gaps FILE] [--objections FILE] [--least N]
    check_board.py --rows ... --against DIR      (exit 1 where DIR's three files are not these bytes)

It reads the same rows and writes the same three files (data/field/board.csv, docs/field/BOARD.md,
docs/field/GAPS.md) from SPEC.md part B alone. It imports nothing of the field's other scripts, takes its
medians, its settled rounds and its rank test another way (the rank counts are the coefficients of a
Gaussian binomial, with a naive count of every order beside it in the tests), and writes its CSV by hand.
`field.py board` holds board.py's files to these byte for byte: where they differ, one of the two is wrong.
"""

import argparse
import functools
import glob
import itertools
import json
import os
import re
import shlex
import statistics
import sys
import tomllib

# (key, title, unit, rule) in the board's order
TABLE = (
    ("warmed", "time, warmed", "ns", "gate"), ("first", "time, first run", "ns", "gate"),
    ("short", "time, first run of a short job", "ns", "gate"), ("piped", "time, first run into a pipe", "ns", "gate"),
    ("second", "time, second run", "ns", "startup"), ("peak", "peak memory", "kB", "gate"),
    ("cpu", "processor time, all processes", "us", "shown"),
    ("after", "still running after its end", "ns", "shown"),
    ("energy", "energy", "uJ", "shown"), ("size_left", "size a run leaves", "bytes", "exact"),
    ("size_program", "size, built program", "bytes", "shown"), ("build_time", "compiling from nothing, time", "ns", "builds"),
    ("build_again", "compiling after an edit, time", "ns", "builds"),
    ("build_peak", "compiling from nothing, memory", "kB", "builds"), ("instructions", "instructions", "count", "shown"),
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
          "best_language,best_mode,best_median,ratio,ratio_low,ratio_high,verdict,"
          "beside_language,beside_mode,beside_median,beside_ratio,beside_low,beside_high,beside_verdict,rounds,date,dry")
WORDS = ("ahead", "level", "behind", "not decided")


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


def ends_of(mine, theirs):
    """SPEC.md B5: the two ends of the interval of mine / theirs, each as (top, bottom), or None. With whole numbers alone,
    and each end is counted again: so many ratios lie before it."""
    counts = gaussian(len(mine), len(theirs))
    total = sum(counts)
    inward = sum(1 for k in range(len(counts)) if 1000 * sum(counts[:k + 1]) < total)
    if inward == 0 or any(b <= 0 for b in theirs):
        return None
    pairs = sorted(itertools.product(mine, theirs), key=functools.cmp_to_key(lambda x, y: x[0] * y[1] - y[0] * x[1]))
    ends = pairs[inward - 1], pairs[len(pairs) - inward]
    for (top, bottom), sign in zip(ends, (1, -1)):
        before = sum(1 for c, b in pairs if sign * (c * bottom - top * b) < 0)
        same = sum(1 for c, b in pairs if c * bottom == top * b)
        if not before < inward <= before + same:
            raise AssertionError("the interval's end isn't where it has to be")
    return ends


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
    ends = ends_of(ours, best)
    if ends is None:
        return "too few", "", ""
    (low_c, low_b), (high_c, high_b) = ends
    over = 100 * low_c > 101 * low_b                    # even the low end is more than 1% above
    under = 101 * high_c < 100 * high_b                 # even the high end is more than 1% below
    inside = 101 * low_c >= 100 * low_b and 100 * high_c <= 101 * high_b
    word = "behind" if over else "ahead" if under else "level" if inside else "not decided"
    return word, places(low_c, low_b, 3), places(high_c, high_b, 3)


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
    twins, rows = [r for r in rows if r.get("again")], [r for r in rows if not r.get("again")]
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
            "unread": set(), "conditions": {}, "floor": {}, "dry": set(), "rows": rows, "twins": twins, "pick": pick, "cpu": {}, "single": set(),
            "typed": {}, "builds": {(r["machine"], r["language"], r["mode"]) for r in rows if r["part"] == "build"}}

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
            data["cpu"][r["session"]] = r.get("cpu") or "not named"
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
                data["typed"][(machine, r["language"], r["mode"])] = r.get("typed")
                put(r, "size_runtime", r.get("runtime_bytes"))
                put(r, "size_install", r.get("install_bytes"))
            continue
        if r.get("status") != "ok" or "suite" not in r:
            continue
        spot = (machine, r["suite"], r["program"])
        if pick.get(spot) != r["session"]:
            continue
        if part == "build":
            data["single"].update({machine} if r.get("alone") is not False and "reading" in r else ())
            if r.get("alone", True):            # else it's a build of every program there is
                if r.get("reading") == "again":
                    put(r, "build_again", r.get("wall_ns"))
                else:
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
                put(r, "after", r.get("after_ns"))
                put(r, "cpu", r.get("cpu_us"))
                for dim in COUNTED + ("minor_faults", "major_faults"):
                    put(r, dim, r.get(dim))
            elif r["reading"] in ("short", "piped", "second"):
                put(r, r["reading"], r["wall_ns"])
                put(r, "size_left", r.get("home_bytes"))            # only the second run has one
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


def root_of(power, n):
    """The largest whole number whose n-th power isn't over `power` (Newton's way down from above)."""
    if power < 1:
        return 0
    x = 1 << (power.bit_length() // n + 1)
    while True:
        y = ((n - 1) * x + power // x ** (n - 1)) // n
        if y >= x:
            return x
        x = y


def middle_ratio(ours, theirs):
    """The geometric mean of the ratios, to three places, half up."""
    n, top, bottom = len(ours), 1, 1
    for one, other in zip(ours, theirs):
        top, bottom = top * one * 2000, bottom * other
    t = (root_of(top // bottom, n) + 1) // 2
    return str(t // 1000) + "." + str(t % 1000).rjust(3, "0")


def seen_from(rows, about):
    """Copies of the rows with other words for who is looked at: `about` says which sides, by language or by language and mode."""
    copies = []
    for row in rows:
        copy = dict(row)
        if "language" in copy:
            home = copy["bar"] if copy.get("tier") == "ours" else copy.get("tier")
            copy.pop("bar", None)
            copy.pop("beside", None)
            copy["tier"] = home
            if any(words in ([copy["language"]], [copy["language"], copy["mode"]]) for words in (name.split(" ", 1) for name in about)):
                copy["bar"], copy["tier"], copy["judged"] = home, "ours", "all"
        copies.append(copy)
    return copies


def cells_of(data, least, beside=False):
    """The cells of who is looked at: (spot, language, mode, dim) -> dict, against the side's bar, or against the tier beside it."""
    cells = {}
    for (machine, language, mode), side in data["side"].items():
        tier = side.get("beside" if beside else "bar")
        if side.get("tier") != "ours" or not tier:
            continue
        for spot in data["got"]:
            if spot[0] != machine:
                continue
            for dim, _, _, rule in TABLE:
                if (dim in WHOLE) != (spot[1] == "-"):
                    continue
                mine = data["got"][spot].get((language, mode), {}).get(dim, [])
                best = lowest(data, spot, dim, tier)
                asked = side.get("judged")
                judged = rule != "shown" and not (rule == "startup" and data["kind"].get(spot) not in ("startup", "whole")) \
                    and (asked == "all" or (isinstance(asked, list) and dim in asked)) \
                    and not (rule == "builds" and (machine not in data["single"] or (machine, language, mode) not in data["builds"]))
                if beside and not judged:
                    continue
                cell = {"judged": judged, "best": best, "ratio": "", "from": "", "to": ""}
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
                    needed = 7 if rule == "builds" and least > 7 else least
                    cell["verdict"], cell["from"], cell["to"] = verdict_of(mine, theirs, rule == "exact", needed)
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


def csv_text(data, cells, other, held):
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
            fields += ["yes" if cell["judged"] else "no", best[1], best[2], best[0], cell["ratio"], cell["from"],
                       cell["to"], cell["verdict"]]
        else:
            fields += [""] * 8
        second = other.get((spot, language, mode, dim))
        whom = second and second["best"] or ("", "", "")
        fields += [whom[1], whom[2], whom[0]] + [second[word] if second else "" for word in ("ratio", "from", "to", "verdict")]
        fields += [data["asked"].get((spot, language, mode), "") if dim == "warmed" else "", data["day"].get(spot, ""),
                   "yes" if side.get("dry") or data["dry"] else "no"]
        lines.append(",".join(quoted(f) for f in fields))
    return "\n".join(lines) + "\n"


def marks(data, spot, language, mode, dim):
    if dim != "warmed":
        return ""
    starts = data["starts"].get((spot, language, mode), [])
    return " ~" * ("never settled" in starts) + " v" * ("slowdown" in starts)


def asked(data, spot, language, mode, dim, best):
    """The mark of a cell that somebody objects to: to its own side, or to the best one it is measured by."""
    names = {language, f"{language} {mode}"}
    if best:
        names |= {best[1], f"{best[1]} {best[2]}"}
    for about, only in data["open"]:
        whom, suite, program = (about.split("/") + [None, None])[:3]
        if whom in names and suite in (None, spot[1]) and program in (None, spot[2]) and only in (None, dim):
            return " ?"
    return ""


def objected_text(listed):
    """The list of all objections, in the file's order: open ones say so."""
    out = ["", "## Objections", "", "Whoever finds something wrong here can say so: `field/README.md` says how. An objection stays "
           "in this list when it's settled.", ""]
    if not listed:
        return out + ["Nobody has objected to anything yet."]
    plain = lambda text: re.sub(r"\s+", " ", str(text)).strip().replace("|", r"\|")
    out += ["| # | day | about | by | what's wrong | settled | what came of it |", "|---|---|---|---|---|---|---|"]
    for number, it in enumerate(listed, 1):
        columns = [str(number), str(it["on"]), plain(it["about"]), plain(it["by"]), plain(it["says"]), str(it.get("settled") or "open"),
                   plain(it.get("outcome") or "")]
        if it.get("dimension"):
            columns[2] += ", " + title_of(it["dimension"])
        if it.get("where"):
            columns[4] += f" ([more]({it['where']}))"
        out.append("| " + " | ".join(columns) + " |")
    return out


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


def within(cell):
    return f"{cell['from']} to {cell['to']}" if cell["from"] else ""


def title_of(dim):
    return TABLE[KEYS.index(dim)][1]


def tier_text(data, cells, held, machine, spots, mine):
    """The table of these sides on one machine, and what it comes to."""
    out, columns = [], []
    for dim in KEYS:
        for language, mode in mine:
            if any(cells.get((spot, language, mode, dim), {}).get("judged") for spot in spots):
                columns.append((language, mode, dim))
    if not columns:
        return ["No judged cell has a reading.", ""]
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
            if cell["from"]:
                words.append(f"({cell['from']} to {cell['to']})")
            if cell["best"]:
                words += [cell["best"][1], cell["best"][2]]
            words.append("**behind**" if cell["verdict"] == "behind" else cell["verdict"])
            texts.append(" ".join(words) + marks(data, spot, language, mode, dim) + asked(data, spot, language, mode, dim, cell["best"]))
        out.append(f"| {label(data, held, spot)} | " + " | ".join(texts) + " |")
    out.append("")
    for word, name in (("Tuning set", "tuning"), ("Hold-out set", "holdout")):
        if name == "holdout" and len(held) == 0:
            out.append("Hold-out set: there is none.")
            break
        tally = dict.fromkeys((*WORDS, "other"), 0)
        for spot in spots:
            if which_set(held, spot[1], spot[2]) != name:
                continue
            for language, mode, dim in columns:
                cell = cells.get((spot, language, mode, dim))
                if cell and cell["judged"]:
                    tally[cell["verdict"] if cell["verdict"] in tally else "other"] += 1
        out.append(f"{word}: {sum(tally.values())} cells: {tally['ahead']} ahead, {tally['level']} level, "
                   f"{tally['behind']} behind, {tally['not decided']} not decided, {tally['other']} without a reading to judge.")
    return out + [""]


def twice_text(data, held, machine, least):
    """The section about what a session measured twice, and about builds made several times."""
    second, final = {}, {}
    for r in data["twins"]:
        spot = (r["machine"], r["suite"], r["program"])
        if spot[0] != machine or r["part"] != "time" or r["status"] != "ok" or data["pick"].get(spot) != r["session"]:
            continue
        mine = second.setdefault((spot, r["language"], r["mode"]), {})
        if r["reading"] == "first":
            mine.setdefault("first", []).append(r["wall_ns"])
            mine.setdefault("peak", []).append(r["peak_kb"])
        elif r["reading"] == "rounds":
            now = (r["attempt"], r["rounds_ns"])
            passes = final.setdefault((spot, r["language"], r["mode"]), {})
            passes[r["pass"]] = max(passes.get(r["pass"], now), now, key=lambda one: one[0])
    for side, passes in final.items():
        second[side]["warmed"] = [settled(rounds)[1] for _, rounds in passes.values()]
    if not any(second.values()):
        return []
    dims = [dim for dim in KEYS if any(dim in found for found in second.values())]
    out = ["### The same side twice", "",
           "Each of these ran once more in every pass, under another name and at another place of the order. The ratio is "
           "the second to the first. It says how far apart this session finds two things that are the same.", "",
           "| program | side | " + " | ".join(map(title_of, dims)) + " |", "|---|---|" + "---|" * len(dims)]
    words = []
    for (spot, language, mode), found in sorted(second.items()):
        line = [label(data, held, spot), f"{language} {mode}"]
        for dim in dims:
            once = data["got"].get(spot, {}).get((language, mode), {}).get(dim, [])
            if not once or not found.get(dim) or mid(once) == 0:
                line.append("")
                continue
            word, low, high = verdict_of(found[dim], once, False, least)
            words.append(word)
            line.append(places(mid(found[dim]), mid(once), 3) + f" ({low} to {high})" * bool(low) + " **apart**" * (word in ("ahead", "behind")))
        out.append("| " + " | ".join(line) + " |")
    far = sum(word in ("ahead", "behind") for word in words)
    out += ["", f"{len(words)} readings, {far} of them surely apart."
            + " **So this session finds differences where there are none: don't trust one of that size.**" * bool(far), ""]
    made = {}
    for r in data["rows"]:
        if r["part"] == "build" and r.get("sha256") and data["pick"].get((machine, r["suite"], r["program"])) == r["session"]:
            made.setdefault((r["language"], r["mode"], r["program_file"]), []).append(r["sha256"])
    if made:
        turns = sorted({f"{language} {mode}" for (language, mode, _), sums in made.items() if len(set(sums)) > 1})
        text = f"{len(made)} programs were built several times each. "
        text += "Every build of a program is the same bytes." if not turns else \
            f"These sides give other bytes each time, and the passes take their builds by turns: {', '.join(turns)}."
        out += [text, ""]
    return out


def alone_text(data, machine, ours):
    """The tables of the sides that are looked at against one other side each."""
    out = []
    for language, mode in ours:
        side, got = data["side"][(machine, language, mode)], {}
        for spot, those in data["got"].items():
            if spot[0] == machine and spot[1] != "-":
                for dim, values in those.get((language, mode), {}).items():
                    got.setdefault(dim, {})[spot] = mid(values)
        shown = [(key, title) for key, title, _, rule in TABLE
                 if key in got and (rule in ("gate", "startup") or rule == "builds" and machine in data["single"])]
        found = []
        for tier in [t for t in (side.get("bar"), side.get("beside")) if t]:
            for (m, lang, how), one in sorted(data["side"].items(), key=lambda item: item[0]):
                if m != machine or one.get("tier") != tier:
                    continue
                line = []
                for key, _ in shown:
                    both = [(value, mid(data["got"][spot][(lang, how)][key])) for spot, value in got[key].items()
                            if key in data["got"][spot].get((lang, how), {})]
                    both = [pair for pair in both if pair[1] > 0]
                    text = middle_ratio(*zip(*both)) if both else ""
                    line.append(text + (f" ({len(both)})" if both and len(both) != len(got[key]) else ""))
                if "".join(line):
                    found.append(f"| {lang} {how} | {tier} | {' | '.join(line)} |")
        if found:
            out += [f"### {side.get('name') or language} (`{language} {mode}`) and one other side at a time", "",
                    "| instead of | tier | " + " | ".join(f"{title} ({len(got[key])})" for key, title in shown) + " |",
                    "|---|---|" + "---|" * len(shown)] + found + [""]
    if not out:
        return []
    return ["No single side is the best in every column of the tables above, and nobody can install them all. Here each "
            "stands alone, all its dimensions beside each other. A number is the geometric mean, over the programs both "
            "have, of its median over the other's; under 1.000 its own is the smaller. How many programs stands in the "
            "column's head, and behind a number that has fewer. It's a look and no verdict: a side that was out after the "
            "first passes has three values a program.", ""] + out


def typed_text(data, machine):
    """The command and the environment of each side."""
    out = []
    for (m, language, mode), how in sorted(data["typed"].items(), key=lambda item: item[0]):
        if m == machine and how:
            plain = lambda word: word if word and word.split() == [word] and "'" not in word and '"' not in word else shlex.quote(word)
            words = [" ".join(map(plain, how["build"] or ())), " ".join(map(plain, how["run"])),
                     " ".join("=".join(pair) for pair in sorted(how["env"].items()))]
            out.append("| " + " | ".join([f"{language} {mode}"] + ["`" + w.replace("|", "\\|") + "`" if w else "" for w in words]) + " |")
    if not out:
        return []
    return ["### What starts each side", "",
            "In the words of `versions.toml` and `ours.toml`, a place in braces. The environment holds nothing else but a path, a "
            "home and a folder for temporary files of its own, the language `C.UTF-8`, and what `suite.toml` says about where the "
            "suite's sources lie.", "", "| side | build | run | environment |", "|---|---|---|---|"] + out + [""]


def spent_lines(holdout):
    """What a set that was worked on is called on the board: one paragraph for each mark, in the file's order."""
    out, draws = [], read_toml(holdout, "draw")
    for mark in read_toml(holdout, "spent"):
        those, draws = [d for d in draws if d["number"] <= mark["after"]], [d for d in draws if d["number"] > mark["after"]]
        names = ", ".join(sorted(itertools.chain.from_iterable(d["held"] for d in those)))
        out += [f"**A hold-out set is spent** ({mark['date']}): {names} count as tuning set. {mark['why']}", ""]
    return out


def held_now(holdout):
    """The names that are held out: those of the draws behind the last mark."""
    marks = [mark["after"] for mark in read_toml(holdout, "spent")]
    return {name for draw in read_toml(holdout, "draw") if all(draw["number"] > after for after in marks) for name in draw["held"]}


def board_text(data, cells, other, held, least, spent=()):
    out = top_lines(data, "The board")
    seen = " and ".join(sorted({side.get("name") or language for (_, language, _), side in data["side"].items() if side.get("tier") == "ours"}))
    made = f"The makers of this tool make {' and '.join(data['makers'])}. " if data["makers"] else ""
    out += [f"**This board is about {seen}.** {made}`field.py board --about SIDE` makes the same board about any other side, from the same rows.", ""]
    out.append("Each cell is the median of the side in its column over that of the best other side of its tier, the interval that "
               "ratio lies in, the other side, and the verdict (`SPEC.md`, B5). Under 1.000 its own is the smaller. A cell is `ahead`, `level` or "
               "`behind` only where the whole interval says so; `not decided` is open. `(h)` is the hold-out set, `+` a program "
               "that is not in the repository, `~` a start that never settled, `v` one that slowed down, `?` a cell that somebody objects to. "
               "Every number of every side is in `data/field/board.csv`.")
    out.append("")
    out += spent
    if data["open"]:
        many = len(data["open"])
        out += [f"**Somebody objects.** {many} of the objections at the end of this page {'are' if many > 1 else 'is'} not settled.", ""]
    machines = sorted({spot[0] for spot in data["got"]})
    for machine in machines:
        out += [f"## {machine}", ""]
        c = data["conditions"].get(machine)
        if c:
            mine = {spot: session for spot, session in data["pick"].items() if spot[0] == machine}
            timed = [r for r in data["rows"] if r["part"] == "time" and mine.get((r["machine"], r["suite"], r["program"])) == r["session"]]
            chips = sorted(data["cpu"].get(session, c.get("cpu") or "not named") for session in mine.values())
            tally = [(chip, len(list(those))) for chip, those in itertools.groupby(chips)]
            if len(tally) > 1:
                chip = "Processors: " + ", ".join(f"{one} ({n} programs)" for one, n in tally)
            else:
                chip = "Processor: " + (tally[0][0] if tally else c.get("cpu") or "not named")
            loads = sorted(r["load"] for r in timed) or [0]
            profiles = sorted({r["profile"] or "none" for r in timed})
            unread = lambda what: "not readable" if (machine, what) in data["unread"] else "read"
            place = f"pinned to core {c['core']}" if "core" in c else f"every program on cores {c['cores']}"
            short = {r["program"]: " ".join([r["program"], *r["args"][1:]]) for r in timed if r["reading"] == "short" and "args" in r}
            short = ("Short jobs, each a tenth of the full one or the nearest size that its program can check: "
                     f"{', '.join(short[name] for name in sorted(short))}. ") if short else ""
            text = (f"{chip}; kernel {c['kernel']}; {place} ({c['core_kind']}). "
                    f"Passes: {max([r['pass'] for r in timed] or [0])}; rounds asked: {c['rounds']}; size: {c['size']}; "
                    f"a verdict needs {least} values a side. {short}"
                    f"Power profile: {', '.join(profiles)}; load average from {loads[0]:.2f} to {loads[-1]:.2f}; "
                    f"network: {c['network']}; clock source: {c['clocksource']}; addresses randomized: "
                    + ("yes" if c.get("aslr") == "2" else f"no ({c.get('aslr')})") + ". "
                    f"Hardware counters: {unread('counters')}; energy: "
                    + ("measured privately, on a machine that lets us read it" if unread("energy") == "not readable" else "read") + ".")
            floors = data["floor"].get(c["session"], [])
            if floors:
                text += (" The launcher's own share, in every reading and subtracted from none: "
                         f"{mid([r['wall_ns'] for r in floors])} ns and {mid([r['peak_kb'] for r in floors])} kB (median of {len(floors)}).")
            speeds = sorted(r["mhz"] for r in timed if r.get("mhz"))
            if speeds:
                text += f" The processor ran at {speeds[0]} to {speeds[-1]} MHz over a start, {mid(speeds)} in the median."
            warmth = sorted(r["heat_c"] for r in timed if r.get("heat_c") is not None)
            if warmth:
                text += f" Its package was at {warmth[0]} to {warmth[-1]} °C when a start began."
            out += [text, ""]
            missing = c.get("absent")
            if missing:
                told = [f"{name} (`{table}`: {why})" for table, name, why in missing]
                out.append(f"**Not on this board,** and so unable to win a cell: {', '.join(told)}.")
            else:
                out.append("The rows don't say which sides of the field were left out." if missing is None
                           else "Every side of the field is on this board.")
            out.append("")
        ours = sorted((language, mode) for (m, language, mode), side in data["side"].items()
                      if m == machine and side.get("tier") == "ours")
        spots = sorted(spot for spot in data["got"] if spot[0] == machine and spot[1] != "-")
        for word, those in (("bar", cells), ("beside", other)):
            for tier in sorted({data["side"][(machine, *o)].get(word) or "" for o in ours} - {""}):
                mine = [o for o in ours if data["side"][(machine, *o)].get(word) == tier]
                names = ", ".join(sorted({data["side"][(machine, *o)].get("name") or o[0] for o in mine}))
                if word == "bar":
                    out += [f"### {names} against the {tier} tier", ""]
                else:
                    there = sorted({side.get("name") or language for (m, language, _), side in data["side"].items()
                                    if m == machine and side.get("tier") == tier})
                    out += [f"### {names} beside the {tier} sides", "",
                            (", ".join(there) if there else "None of them is on this board") + ". The same rules, and not part of the "
                            "bar: a cell closes without them. Every loss to them is in `GAPS.md` too.", ""]
                out += tier_text(data, those, held, machine, spots, mine)
        out += alone_text(data, machine, ours)
        out += twice_text(data, held, machine, least)
        out += typed_text(data, machine)
        whole = sorted((k for k in cells if k[0][0] == machine and k[0][1] == "-"), key=lambda k: (k[1], k[2], KEYS.index(k[3])))
        if whole:
            out += ["### Size on disk, without a program", "", "| side | dimension | bytes | best of the tier | ratio | verdict |",
                    "|---|---|---|---|---|---|"]
            for spot, language, mode, dim in whole:
                cell = cells[(spot, language, mode, dim)]
                values = data["got"][spot].get((language, mode), {}).get(dim, [])
                best = f"{cell['best'][1]} {cell['best'][2]}: {cell['best'][0]}" if cell["best"] else ""
                out.append(f"| {language} {mode} | {title_of(dim)} | {mid(values) if values else ''} | {best} | {cell['ratio']} | "
                           f"{cell['verdict']}{asked(data, spot, language, mode, dim, cell['best'])} |")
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
                mark = marks(data, spot, language, mode, dim) + asked(data, spot, language, mode, dim, cell["best"])
                out.append(f"| {label(data, held, spot)} | {language} {mode} | {title_of(dim)}{mark} | "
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
    return "\n".join(out + objected_text(data["objected"])) + "\n"


def behind_text(data, cells, held, notes):
    """The lines of the cells that are behind, the largest ratio first; none where there are none."""
    flat = lambda k: (k[0][0], k[0][1], k[0][2], k[1], k[2], k[3])
    behind = [k for k, cell in cells.items() if cell["verdict"] == "behind"]
    behind.sort(key=lambda k: (-int(cells[k]["ratio"].replace(".", "") or 0), flat(k)))
    out = []
    if behind:
        out += ["| # | machine | side | program | dimension | ratio | interval | the best side | note |", "|---|---|---|---|---|---|---|---|---|"]
    for number, key in enumerate(behind, 1):
        spot, language, mode, dim = key
        cell = cells[key]
        gap = notes.get(f"{language} {mode}/{spot[1]}/{spot[2]}/{dim}", {})
        note = (("**at the edge** " if gap.get("edge") else "") + gap.get("note", "")).strip()
        named = "-" if spot[1] == "-" else label(data, held, spot)
        out.append(f"| {number} | {spot[0]} | {language} {mode} | {named} | "
                   f"{title_of(dim)}{marks(data, spot, language, mode, dim)}{asked(data, spot, language, mode, dim, cell['best'])} | "
                   f"{cell['ratio']} | {within(cell)} | {cell['best'][1]} {cell['best'][2]} | {note} |")
    return out


def gaps_text(data, cells, other, held, notes):
    out = top_lines(data, "The gaps")
    out += ["Every cell of the board that is behind, the largest first; then every other cell that is open; "
            "then every start that never settled. Made from the same rows as `BOARD.md`, with its marks; the notes are `gaps.toml`'s.",
            "", "## Behind", ""]
    named = lambda spot: "-" if spot[1] == "-" else label(data, held, spot)
    out += behind_text(data, cells, held, notes) or ["No cell is behind."]
    if any(side.get("beside") for side in data["side"].values()):
        out += ["", "## Behind a side beside the bar", "", "These close or open no cell.", ""]
        out += behind_text(data, other, held, {}) or ["No cell is behind one of them."]
    out += ["", "## Open for another reason", ""]
    waiting = [k for k, cell in cells.items() if cell["judged"] and cell["verdict"] not in ("ahead", "level", "behind")]
    if waiting:
        out += ["| machine | side | program | dimension | why | ratio | interval |", "|---|---|---|---|---|---|---|"]
        for spot, language, mode, dim in sorted(waiting, key=lambda k: (k[0][0], k[1], k[2], k[0][1], k[0][2], KEYS.index(k[3]))):
            cell = cells[(spot, language, mode, dim)]
            out.append(f"| {spot[0]} | {language} {mode} | {named(spot)} | {title_of(dim)}{asked(data, spot, language, mode, dim, cell['best'])} | "
                       f"{cell['verdict']} | {cell['ratio']} | {within(cell)} |")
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
            "(`SPEC.md`, A5). The second run is judged in suites of whole runs alone (`startup` and `whole`)."]
    return "\n".join(out) + "\n"


def three(paths, holdout, gaps, least, about=(), objected=None):
    """{relative path: text} of the three files."""
    rows = read_rows(paths)
    if not any(r["part"] == "time" for r in rows):
        raise SystemExit("check_board.py: the rows hold no measurement")
    makers = {row.get("name") or row["language"] for row in rows if row.get("tier") == "ours"}
    data = gather(seen_from(rows, about) if about else rows)
    data["makers"] = sorted(makers)
    data["objected"] = read_toml(objected, "objection")
    data["open"] = [(it["about"], it.get("dimension")) for it in data["objected"] if not it.get("settled")]
    held = held_now(holdout)
    notes = {} if about else {gap["cell"]: gap for gap in read_toml(gaps, "gap")}
    least = least or (7 if data["dry"] else 11)
    cells, other = cells_of(data, least), cells_of(data, least, beside=True)
    return {os.path.join("data", "field", "board.csv"): csv_text(data, cells, other, held),
            os.path.join("docs", "field", "BOARD.md"): board_text(data, cells, other, held, least, spent_lines(holdout)),
            os.path.join("docs", "field", "GAPS.md"): gaps_text(data, cells, other, held, notes)}


def main(argv=None):
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rows", nargs="+", required=True)
    ap.add_argument("--out")
    ap.add_argument("--against")
    ap.add_argument("--holdout", default=os.path.join(here, "holdout.toml"))
    ap.add_argument("--gaps", default=os.path.join(here, "gaps.toml"))
    ap.add_argument("--objections", default=os.path.join(here, "objections.toml"))
    ap.add_argument("--least", type=int)
    ap.add_argument("--about", action="append", default=[])
    a = ap.parse_args(argv)
    if not a.out and not a.against:
        ap.error("--out DIR or --against DIR")
    files = three(a.rows, a.holdout, a.gaps, a.least, a.about, a.objections)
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
