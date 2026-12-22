#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: CC-BY-4.0
"""Every measured figure of docs/research/kept-profile.md, from the rows beside
this file: `python3 figures.py`."""
import csv, os, statistics as st

HERE = os.path.dirname(os.path.abspath(__file__))


def rows(name):
    with open(os.path.join(HERE, name), newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def say(what, value):
    print("%-70s %s" % (what, value))


# ----- what setting the sample point costs, once a run
arm = {}
for r in rows("arming.tsv"):
    arm.setdefault(r["side"], []).append(int(r["ins_u"]))
off, on = arm["p1-zero"], arm["p1-armed"]
say("the sample point set, least of 30 / least of the first 15 / median",
    "+%d / +%d / +%d" % (min(on) - min(off), min(on[:15]) - min(off[:15]), st.median(on) - st.median(off)))
say("a one-line run in the prototype, median", "%d" % st.median(off))

# ----- one sample
taken = {(r["program"], r["side"]): int(r["samples"]) for r in rows("samples-taken.tsv")}
ins = {}
for r in rows("sample.tsv"):
    ins.setdefault((r["program"], r["side"]), []).append(int(r["ins_u"]))
costs, shares = [], []
for p in dict.fromkeys(k[0] for k in ins):
    g = lambda s: min(ins[(p, s)])
    pairs = [("q14", "q16"), ("q12", "q14"), ("q12", "q16")]
    per = [(g(a) - g(b)) / (taken[(p, a)] - taken[(p, b)]) for a, b in pairs if taken[(p, a)] != taken[(p, b)]]
    share = 100 * per[-1] * taken[(p, "q14")] / g("none")
    costs += per
    shares.append(share)
    say("one sample, %s" % p, "%s instructions; at 2^14 %.4f%% of the run" % (", ".join("%.0f" % c for c in per), share))
say("one sample, least and most", "%.0f to %.0f; %.4f%% to %.3f%% of a run" % (min(costs), max(costs), min(shares), max(shares)))

# ----- who is sampled
LEFT_OUT = {"examples", "cigo's helper scripts", "typed corpus, as lowered"}
scripts = {}
for r in rows("runs.tsv"):
    d = scripts.setdefault((r["set"], r["group"], r["script"]), {"exit": r["m1_exit"], "steps": None, "ms": [], "top": {}})
    if r["steps"] == "NA":
        continue
    if r["kind"] == "not-armed":
        d["steps"] = int(r["steps"])
        d["ms"].append(float(r["run_ms"]))
    elif r["kind"] != "warm-up":
        d["top"][int(r["quantum"])] = (int(r["samples"]), int(r["top_samples"]), r["top_function"])
sets = {"everyday": [], "compute": [], "cigo": []}
for (set_, group, script), d in scripts.items():
    if set_ == "everyday" and group in LEFT_OUT and d["exit"] != "0":
        continue
    sets[set_].append((script, d))
for name, items in sets.items():
    steps = sorted(d["steps"] for _, d in items if d["steps"] is not None)
    say("%s: scripts, median steps of a run" % name, "%d, %d" % (len(items), st.median(steps)))
    for q in (4096, 16384, 65536):
        top = [d["top"].get(q, (0, 0, ""))[1] for _, d in items]
        say("  a function with 1, 4 and 16 samples at 2^%d" % (q.bit_length() - 1),
            "%d, %d, %d" % tuple(sum(t >= n for t in top) for n in (1, 4, 16)))
none = sum(1 for _, d in sets["everyday"] if not d["top"].get(16384, (0,))[0])
say("everyday scripts that take no sample at 2^14", "%d of %d" % (none, len(sets["everyday"])))
c = dict(sets["compute"])["closures.cig"]["top"]
for q in (4096, 16384):
    say("closures at 2^%d: samples, of the function with most" % (q.bit_length() - 1), "%d, %d in %s" % c[q])

# ----- a recording
made = {(r["part"], r["program"], r["side"]): r for r in rows("recordings-made.tsv")}
a = {}
for r in rows("recording.tsv"):
    a.setdefault((r["program"], r["side"]), []).append(int(r["ins_u"]))
for p in ("closures", "nbody"):
    g = lambda s: min(a[(p, s)])
    n = int(made[("A", p, "m8")]["recordings"])
    more = (g("m8") - g("starter")) / n / 1024
    fast = (g("plain") - 1_400_000) / int(made[("A", p, "plain")]["steps"])
    say("a recorded step against a fast one, %s" % p, "%.2f times" % ((more + fast) / fast))
b = {}
for r in rows("recordings.tsv") + rows("recordings-cigo.tsv"):
    b.setdefault((r["program"], r["side"]), []).append(int(r["ins_u"]))
natural, starter = [], []
for p in dict.fromkeys(k[0] for k in b):
    g = lambda s: min(b[(p, s)])
    m = made.get(("B", p, "natural"))
    starter.append((100 * (g("starter") - g("plain")) / g("plain"), p))
    if m and int(m["recordings"]) and int(m["recordings"]) == 1:
        natural.append((100 * (g("natural") - g("starter")) / g("plain"), p))
say("one recording of 1,024 steps, of the run", "%.2f%% (%s) to %.2f%% (%s)" % (min(natural) + max(natural)))
say("carried from the start on the machine that records, nothing recorded", "up to %.2f%% (%s)" % max(starter))

# ----- the kept file
for name, file in (("cigo, 200 runs", "kept-cigo.tsv"), ("cigo, 200 runs, 2^12", "kept-cigo-4096.tsv")):
    r = [x for x in rows(file) if x["chain"] == "study"]
    wrote = [int(x["run"]) for x in r if x["wrote"] == "1"]
    rec = sum(int(x["recordings"]) for x in r if x["recordings"] not in ("0", "-"))
    say("%s: runs that write, recordings, bytes at the end" % name, "%s, %d, %s" % (wrote, rec, r[-1]["merged_bytes"]))
r = [x for x in rows("kept-compute.tsv") if x["chain"] == "study"]
wrote = [(x["script"], int(x["run"])) for x in r if x["wrote"] == "1"]
last = {}
for x in r:
    if int(x["merged_bytes"] or 0):
        last[x["script"]] = (int(x["merged_bytes"]), int(x["top_bucket"]))
say("benchmark programs, ten runs each: runs that write", "%d of %d, all at run %s" % (len(wrote), len(r), sorted({n for _, n in wrote})))
sizes = sorted((v[0], k) for k, v in last.items())
say("  the kept profile, bytes", "%d to %d, then %s" % (sizes[0][0], sizes[-2][0], sizes[-1]))
say("  programs with 16 samples in one function, and warm ones under it",
    "%d and %d" % (sum(v[1] >= 4 for v in last.values()), sum(v[1] < 4 for v in last.values())))
