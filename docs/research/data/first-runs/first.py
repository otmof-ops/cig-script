#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""first.py: whole first runs of scripts that a home has never seen, by several cigs, all of them in turns.

    python3 first.py --side NAME=CIG[,VARIABLE=VALUE...] ... [--home new|known] [--rounds N] [--cpus 0-3] [--out ROWS.tsv] SCRIPT[:ARGUMENT] ...

`cig-cherry` is the one that lies beside each CIG. A home that is `known` has run another script before, so that cig knows its
compiler; one that is `new` has nothing. Each run has a home of its own. Rows: home, script, side, round, microseconds of
the clock from the start to the end, microseconds of the processor in the run itself; and of the last round the steps after
which the run asked, and from which on it had machine code, the last time it did. `table.py` makes the ratios of them.
"""
import os
import re
import resource
import shutil
import signal
import statistics as st
import subprocess
import sys
import tempfile
import time

BEFORE = "roll t = 0\nfor i in 0..3000000 {\n  t = (t + i * 7) % 1000003\n}\nexhale t\n"


def take(name, default, many=False):
    got = []
    while name in sys.argv:
        i = sys.argv.index(name)
        got.append(sys.argv[i + 1])
        del sys.argv[i : i + 2]
    return got if many else (got[-1] if got else default)


def run(cig, script, args, home, more, tiers=False):
    env = {"PATH": "/usr/bin:/bin", "HOME": home, "CIGSCRIPT_HOME": home + "/c", "CIG_SEAL_KEY": "file", "LANG": "C.UTF-8", "CIG_MAX_STEPS": "0", **more}
    command = [cig, "run", *(["--explain-tiers"] if tiers else []), script, "--", *args]
    out = tempfile.TemporaryFile()
    begin = time.perf_counter_ns()
    child = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=out)
    _, status, used = os.wait4(child.pid, 0)
    took = time.perf_counter_ns() - begin
    child.returncode = os.waitstatus_to_exitcode(status)
    out.seek(0)
    text = out.read().decode(errors="replace")
    if child.returncode != 0:
        sys.exit(f"{command} ended with {child.returncode}: {text[-400:]}")
    return took // 1000, int((used.ru_utime + used.ru_stime) * 1e6), text


def left_behind(home):
    """End what a run of this home left at work, and nothing else: it's told by its environment."""
    mark = ("CIGSCRIPT_HOME=" + home + "/c").encode()
    for _ in range(200):
        found = []
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                with open(f"/proc/{pid}/environ", "rb") as f:
                    if mark in f.read().split(b"\0"):
                        found.append(int(pid))
            except OSError:
                pass
        # The compiler itself is started with no environment: it's a child of the one that has it.
        for pid in list(found):
            try:
                with open(f"/proc/{pid}/task/{pid}/children") as f:
                    found += map(int, f.read().split())
            except OSError:
                pass
        if not found:
            return
        for pid in found:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        time.sleep(0.005)


def number(text):
    word = text.replace(",", "").split()
    return int(float(word[0]) * (1e6 if "million" in text else 1))


def main():
    sides = []
    for side in take("--side", None, many=True):
        name, rest = side.split("=", 1)
        cig, *more = rest.split(",")
        sides.append((name, os.path.abspath(cig), dict(x.split("=", 1) for x in more)))
    homes = take("--home", "known").split(",")
    rounds = int(take("--rounds", "15"))
    cpus = take("--cpus", None)
    rows = take("--out", None)
    tiers = take("--tiers", "yes") == "yes"
    if cpus:
        a, _, b = cpus.partition("-")
        os.sched_setaffinity(0, range(int(a), int(b or a) + 1))
    out = open(rows, "a") if rows else None
    work = tempfile.mkdtemp(prefix="first-runs.", dir="/dev/shm" if os.path.isdir("/dev/shm") else None)
    before = work + "/before.cig"
    open(before, "w").write(BEFORE)
    known = {}
    for name, cig, more in sides:
        known[name] = f"{work}/known-{len(known)}"
        os.mkdir(known[name])
        for _ in range(2):
            run(cig, before, [], known[name], more)
            time.sleep(0.4)
    try:
        for home in homes:
            print(f"home {home}, medians of {rounds} first runs in ms" + "".join(f"{n:>14}" for n, _, _ in sides))
            sums = {n: [] for n, _, _ in sides}
            for script in sys.argv[1:]:
                script, _, args = script.partition(":")
                named = os.path.basename(script) + (":" + args if args else "")
                got = {n: [] for n, _, _ in sides}
                asks = {}
                for turn in range(rounds):
                    # The order goes round, so that no side is always behind the same other one.
                    k = turn % len(sides)
                    for name, cig, more in sides[k:] + sides[:k]:
                        own = f"{work}/h{turn}-{name}"
                        if home == "known":
                            shutil.copytree(known[name], own, symlinks=True)
                        else:
                            os.mkdir(own)
                        # The last round says when the code came. It costs a run nothing but the lines at its end.
                        last = tiers and turn == rounds - 1
                        wall, cpu, text = run(cig, script, args.split() if args else [], own, more, last)
                        got[name].append(wall)
                        said = re.search(r"asked cig-cherry after ([\d.,]+(?: million)?) steps and has had it since step ([\d.,]+(?: million)?)", text)
                        if last:
                            asks[name] = tuple(number(x.rstrip(".,")) for x in said.groups()) if said else None
                        if out:
                            a = asks.get(name) or ("", "") if last else ("", "")
                            out.write("\t".join(map(str, (home, named, name, turn + 1, wall, cpu, *a))) + "\n")
                            out.flush()
                        # What the run left behind may be at work: it isn't to stand in the next one's way.
                        left_behind(own)
                        shutil.rmtree(own, ignore_errors=True)
                line = f"{named:34}"
                first = st.median(got[sides[0][0]])
                for n, _, _ in sides:
                    m = st.median(got[n])
                    sums[n].append(m / first)
                    line += f"{m / 1000:8.1f} {m / first:5.2f}"
                print(line + "   " + " ".join(f"{(a or ('-', '-'))[0]}/{(a or ('-', '-'))[1]}" for a in (asks.get(n) for n, _, _ in sides)), flush=True)
            print(f"{'geometric mean':34}" + "".join(f"{'':8} {st.geometric_mean(sums[n]):5.3f}" for n, _, _ in sides))
    finally:
        shutil.rmtree(work, ignore_errors=True)


main()
