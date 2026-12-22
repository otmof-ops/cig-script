#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""time.py: a script's first, second and later runs, timed side by side.

    time.py --old CIG --new CIG --repo CIG-SCRIPT --cores 2,3 [--rounds 201] --out timed.tsv WORK

Four scripts on seven sides, every pair once a round in a random order, each run in a fresh copy of the home that
side is about: one that has run another script (a first run), the same script once (a second), or three times (a
later one). A run is started from a core kept busy (timed.c), pinned to CORES, at a real-time priority, so other
work on the machine does not take the core from it; with two cores a `cig __lower` left behind has one of its own,
and with one it shares it. Kept: every sample, in milliseconds. WORK is a scratch folder on the file system the
homes are to be on, removed at the end."""
import argparse, os, random, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = ["bench/compute/hello.cig", "examples/tasks.cig", "examples/lab-pipeline.cig", "bench/engines/lines-500.cig"]
SIDES = [("tree-walker", "new", 0, ["--engine", "tree"])]
SIDES += [("%s %s" % (s, name), s, before, []) for s in ("old", "new") for before, name in ((0, "first"), (1, "second"), (3, "later"))]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--old", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--repo", required=True)
    p.add_argument("--cores", required=True)
    p.add_argument("--rounds", type=int, default=201)
    p.add_argument("--out", required=True)
    p.add_argument("work")
    a = p.parse_args()
    work = os.path.abspath(a.work)
    if os.path.exists(work):
        sys.exit("time.py: %s is there already" % work)
    os.makedirs(work + "/cwd", mode=0o700)
    try:
        subprocess.run(["cc", "-O2", "-o", work + "/timed", HERE + "/timed.c"], check=True)
        measure(a, work, {"old": os.path.abspath(a.old), "new": os.path.abspath(a.new)})
    finally:
        shutil.rmtree(work, ignore_errors=True)


def env_for(home, **more):
    e = {"PATH": "/usr/bin:/bin", "HOME": home, "CIGSCRIPT_HOME": home + "/cig", "CIG_SEAL_KEY": "file", "CIG_DOCTOR": "0",
         "CIG_REPORTS": "never", "NO_COLOR": "1", "TZ": "UTC"}
    e.update(more)
    return ["%s=%s" % kv for kv in e.items()]


def measure(a, work, cigs):
    def plain(cig, argv, home, **more):
        subprocess.run(["env", "-i"] + env_for(home, **more) + [cig] + argv, cwd=work + "/cwd", stdin=subprocess.DEVNULL,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def lowering():
        return subprocess.run(["pgrep", "-x", "-f", ".*/work-cig-(old|new) __lower .*"], stdout=subprocess.DEVNULL).returncode == 0

    for s in cigs:  # under a name of its own, so that a lowering left behind can be told and waited for
        shutil.copy(cigs[s], work + "/work-cig-" + s)
        cigs[s] = work + "/work-cig-" + s
    with open(work + "/cwd/other.cig", "w") as f:
        f.write('exhale "another script"\n')
    names = []
    for path in SCRIPTS:
        shutil.copy(os.path.join(a.repo, path), work + "/cwd")
        names.append(os.path.basename(path))
    for s, cig in cigs.items():
        os.makedirs("%s/home-%s-0" % (work, s), mode=0o700)
        plain(cig, ["run", "--engine", "tree", "other.cig"], "%s/home-%s-0" % (work, s))
        for n in names:
            for before in (1, 3):
                home = "%s/home-%s-%d-%s" % (work, s, before, n)
                shutil.copytree("%s/home-%s-0" % (work, s), home, symlinks=True)
                for _ in range(before):
                    plain(cig, ["run", n], home, CIG_AUTO_LOWER="wait")
    rng = random.Random(1)
    with open(a.out, "w") as out:
        out.write("round\tscript\tside\tms\texit\n")
        for r in range(a.rounds):
            pairs = [(n, side) for n in names for side in SIDES]
            rng.shuffle(pairs)
            for n, (side, s, before, extra) in pairs:
                home = work + "/home"
                shutil.rmtree(home, ignore_errors=True)
                shutil.copytree("%s/home-%s-%d%s" % (work, s, before, "-" + n if before else ""), home, symlinks=True)
                cmd = ["sudo", "-n", "env", "-i"] + env_for(home) + ["taskset", "-c", a.cores, "chrt", "-f", "50", work + "/timed"]
                cmd += [str(os.getuid()), str(os.getgid()), cigs[s], "run"] + extra + [n]
                p = subprocess.run(cmd, cwd=work + "/cwd", stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, check=True)
                took, code = p.stdout.split()
                while lowering():
                    time.sleep(0.002)
                out.write("%d\t%s\t%s\t%.4f\t%d\n" % (r, n, side, int(took) / 1e6, int(code)))


main()
