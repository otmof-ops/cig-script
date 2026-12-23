#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""ask.py: what one question costs, by the length of the script it is about.

    ask.py --cig CIG --core N [--rounds 3] --out asked.tsv WORK

A question is `cig cherry __warm --background -- SCRIPT`, which a run starts when its profile has settled, and
everything that starts: cig itself, `cig-cherry --versions` where the compiler is not known, and its one or two
answers. CIG has cig-cherry beside it. The home has asked this compiler before, about another script, so what is
paid once a machine (its bytes hashed) is not in the count. Each script has the same hot loop, 300,000 turns, and
after it functions of nine lines (`code`) or comments (`comment`) up to a length. Counted with
bench/results/2026-12-23-first-runs/counted.c: user and kernel instructions on one performance core, the least of
ROUNDS copies of one settled home. Beside the question: the run that asks and the same run with `CIG_WARM=off`,
each its own process alone, and a run after the verdict. WORK is a scratch folder, removed at the end."""
import argparse, os, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
COUNTED = os.path.join(HERE, "../../../../bench/results/2026-12-23-first-runs/counted.c")
HOT = "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(%d)\n"
FUNCTION = ("pull f%d(a, b) {\n  roll x = a + %d\n  if x > b {\n    x -= b\n  } else {\n    x = x * 2\n  }\n"
            "  stick m = {k: x, w: [a, b, %d]}\n  snuff m.k + m.w.len()\n}\n")
COMMENT = "# a line of a comment that says nothing, to make this script longer\n"
SIZES = [("code", n) for n in (0, 2000, 4000, 8000, 16000, 32000, 64000, 128000, 256000)] + [("comment", 64000), ("comment", 256000)]


def script(kind, size):
    text, n = HOT % 300000, 0
    while len(text) < size:
        text += FUNCTION % (n, n, n) if kind == "code" else COMMENT
        n += 1
    return text


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--cig", required=True)
    p.add_argument("--core", required=True)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--out", required=True)
    p.add_argument("work")
    a = p.parse_args()
    cig, work = os.path.abspath(a.cig), os.path.abspath(a.work)
    if os.path.exists(work):
        sys.exit("ask.py: %s is there already" % work)
    os.makedirs(work + "/cwd", mode=0o700)
    try:
        counter = work + "/counted"
        subprocess.run(["cc", "-O2", "-o", counter, COUNTED], check=True)
        measure(a, cig, work, counter)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def env_for(home, **more):
    e = {"PATH": "/usr/bin:/bin", "HOME": home, "CIGSCRIPT_HOME": home + "/cig", "CIG_SEAL_KEY": "file", "CIG_DOCTOR": "0",
         "CIG_REPORTS": "never", "NO_COLOR": "1", "TZ": "UTC", "CIG_AUTO_LOWER": "wait"}
    e.update(more)
    return e


def counted(a, counter, how, argv, env, work):
    try:
        with open("/sys/bus/event_source/devices/cpu_core/type") as f:
            pmu = f.read().strip()
    except FileNotFoundError:
        pmu = "0"
    out = work + "/count"
    cmd = ["sudo", "-n", "env", "-i"] + ["%s=%s" % kv for kv in env.items()] + ["taskset", "-c", a.core, counter]
    p = subprocess.run(cmd + [str(os.getuid()), str(os.getgid()), how, out, pmu] + argv, cwd=work + "/cwd", stdin=subprocess.DEVNULL,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=900)
    if p.returncode != 0:
        sys.exit("ask.py: %s: exit %d: %s" % (argv, p.returncode, p.stderr.decode("utf-8", "replace")[-300:]))
    with open(out) as f:
        return sum(map(int, f.read().split()))


def ended(log):
    """What the look came to, once the process that nobody waits for has written it."""
    for _ in range(2400):
        if os.path.exists(log):
            with open(log) as f:
                said = f.read()
            if "ended" in said:
                return said.split("ended ", 1)[1].split("\n")[0]
        time.sleep(0.05)
    sys.exit("ask.py: the question did not end")


def measure(a, cig, work, counter):
    def fresh(name, into):
        shutil.rmtree(into, ignore_errors=True)
        shutil.copytree(work + "/" + name, into, symlinks=True)

    def write(name, text):
        with open(work + "/cwd/" + name, "w") as f:
            f.write(text)

    home, log = work + "/home", work + "/log"
    os.makedirs(work + "/seed", mode=0o700)
    write("other.cig", HOT % 290000)
    for _ in range(5):
        counted(a, counter, "own", [cig, "run", "other.cig"], env_for(work + "/seed", CIG_WARM="wait"), work)
    names = ["question", "asking_run", "same_run_warm_off", "run_after"]
    with open(a.out, "w") as out:
        out.write("\t".join(["kind", "bytes"] + names + ["came_to"]) + "\n")
        for kind, size in SIZES:
            text, least, came = script(kind, size), {}, ""
            write("s.cig", text)
            fresh("seed", work + "/settled")
            for _ in range(6):
                counted(a, counter, "own", [cig, "run", "s.cig"], env_for(work + "/settled", CIG_WARM="off"), work)

            def keep(name, n):
                least[name] = min(least.get(name, n), n)

            on, off = env_for(home, CIG_INTERNAL_WARM_LOG=log), env_for(home, CIG_WARM="off")
            for _ in range(a.rounds):
                fresh("settled", home)
                keep("question", counted(a, counter, "all", [cig, "cherry", "__warm", "--background", "--", "s.cig"], on, work))
                came = ended(log)
                keep("run_after", counted(a, counter, "own", [cig, "run", "s.cig"], on, work))
                os.remove(log)
                fresh("settled", home)
                keep("asking_run", counted(a, counter, "own", [cig, "run", "s.cig"], on, work))
                ended(log)
                os.remove(log)
                fresh("settled", home)
                keep("same_run_warm_off", counted(a, counter, "own", [cig, "run", "s.cig"], off, work))
            out.write("\t".join(map(str, [kind, len(text)] + [least[n] for n in names] + [came])) + "\n")
            out.flush()


main()
