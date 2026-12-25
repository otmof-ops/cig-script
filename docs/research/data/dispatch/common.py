"""common.py: what every script of this folder shares: the programs, the binary, the scratch home, how a run is started.

CIG, COMPUTE, HOME_DIR, LAUNCH, VALGRIND and SMALL come from the environment (see README.md): nothing here names a machine.
"""
import glob, os, subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
CIG = os.environ["CIG"]                      # the release binary measured (static musl)
COMPUTE = os.environ["COMPUTE"]              # cig-script's bench/compute
HOME_DIR = os.environ["HOME_DIR"]            # a scratch home that has been run in once
LAUNCH = os.environ.get("LAUNCH", "")        # a small program that drops to a uid and gid and execs (perf needs root)
VALGRIND = os.environ.get("VALGRIND", "")    # the prefix valgrind is installed in
SMALL = os.environ.get("SMALL", "")          # a wrapper that runs a command under a memory and time ceiling
CPU = os.environ.get("CPU", "4")             # one performance core

NAMES = ["closures", "csv", "deltablue", "dispatch", "fannkuch", "fib", "json", "json-deep", "lists", "loop", "mandel",
         "maps", "nbody", "regex-ish", "richards", "sieve", "spectral", "strbuild", "strings", "trees", "words"]
PROGRAMS = {n: os.path.join(COMPUTE, n + ".cig") for n in NAMES}

BASE_ENV = {"PATH": "/usr/bin:/bin", "HOME": HOME_DIR, "CIGSCRIPT_HOME": HOME_DIR + "/c", "CIG_SEAL_KEY": "file",
            "CIG_REPORTS": "never", "CIG_DOCTOR": "0", "NO_COLOR": "1", "CIG_MAX_STEPS": "0"}
BYTECODE = {**BASE_ENV, "CIG_WARM": "off", "CIG_NATIVE": "0"}   # a run that stays on the bytecode


def small(cmd, mem="1500M", secs="120"):
    return ([SMALL, mem, secs, "--"] if SMALL else []) + cmd


def envi(env):
    return ["env", "-i"] + [f"{k}={v}" for k, v in env.items()]


def run(cmd, env, **kw):
    """One run as the calling user, under the ceiling."""
    return subprocess.run(small(envi(env) + cmd), stdin=subprocess.DEVNULL, capture_output=True, text=True, cwd=HOME_DIR, **kw)


EVENTS = ["cpu_core/instructions/u", "cpu_core/cycles/u", "cpu_core/branches/u", "cpu_core/branch-misses/u"]


def perf_stat(cmd, env, events=EVENTS):
    """Counts of one run: perf as root, the program as the calling user, on one core."""
    full = (["sudo", "-n"] + envi(env) + ["taskset", "-c", CPU, "perf", "stat", "-x,", "-e", ",".join(events), "--",
            LAUNCH, str(os.getuid()), str(os.getgid())] + cmd)
    r = subprocess.run(full, stdin=subprocess.DEVNULL, capture_output=True, text=True, cwd=HOME_DIR)
    out = {}
    for line in r.stderr.splitlines():
        f = line.split(",")
        if len(f) > 3 and f[0].isdigit():
            out[f[2]] = int(f[0])
    return [out.get(e) for e in events], r.stdout


def expect(name):
    return open(os.path.join(COMPUTE, name + ".expect")).read()
