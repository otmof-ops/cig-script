#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Time the runs of scripts on their two paths, for runs.tsv and the figures of section 9 of learning.md.

    runs.py OUT N HOW SET BIN SCRIPTS [CASE...]

OUT      the file the rows go to
N        runs of each case on each path
HOW      pinned: on one performance core; free: as a user runs it; busy: free, with a program spinning on every core
SET      own:  the scripts of SCRIPTS that compile themselves, left alone with CIG_WARM=wait until they have
         hand: every script of SCRIPTS, after `cig cherry warm`
         cigo: cigo's thirteen commands after `cig cherry warm`; SCRIPTS is a checkout of cig-orchestrator
BIN      a folder with a cig that has probe.patch, and the cig-cherry that goes with it
SCRIPTS  bench/compute, for the first two sets

IN_A_ROW=1 keeps each case's runs together, the path drawn for each. Otherwise all runs are in one random order.
A row a run: the case, the path, its place in the order, the exit status, the process's CPU time and wall time (ns), and what the
probe wrote: CPU time as the module opens, as the script starts and as it ends, the script's wall time, its steps, the core at both
ends, 4,500 cycles of waiting multiplies timed at both ends, and whether native code was attached."""
import glob, os, random, shutil, subprocess, sys, tempfile, time

out, n, how, which, bins, scripts = os.path.abspath(sys.argv[1]), int(sys.argv[2]), sys.argv[3], sys.argv[4], *map(os.path.abspath, sys.argv[5:7])
only = sys.argv[7:]
cig = os.path.join(bins, "cig")
home = tempfile.mkdtemp(prefix="cig-paces-")
os.makedirs(home + "/tmp")
probe = home + "/probe.tsv"
env = {"PATH": "/usr/bin:/bin", "HOME": home, "CIGSCRIPT_HOME": home + "/cig", "CIG_SEAL_KEY": "file", "CIG_REPORTS": "never", "CIG_DOCTOR": "0",
       "NO_COLOR": "1", "TMPDIR": home + "/tmp", "TZ": "UTC", "CIG_MAX_STEPS": "0", "CIG_PROBE": probe}
COMMANDS = [("version", None, ["--version"]), ("help", None, ["--help"]), ("list", None, ["list"]), ("audit-52", None, ["audit"]),
            ("audit-one", None, ["audit", "task-01"]), ("blacklist-why", None, ["blacklist", "why", "example.invalid"]),
            ("run-task", None, ["run", "--no-box", "task-01"]), ("hook-benign", "hook-benign.json", ["agent", "hook", "claude-code"]),
            ("hook-curl-sh", "hook-curl-sh.json", ["agent", "hook", "claude-code"]), ("hook-heredoc", "hook-heredoc.json", ["agent", "hook", "claude-code"]),
            ("hook-200", "hook-200-commands.json", ["agent", "hook", "claude-code"]), ("guard-benign", "guard-benign.in", ["guard", "check-line"]),
            ("guard-curl-sh", "guard-curl-sh.in", ["guard", "check-line"])]
cwd = home
if which == "cigo":
    env.update({"CIGO_HOME": home + "/cigo", "XDG_CONFIG_HOME": home + "/.config", "CI": "", "CIGO_REHEARSE": "never", "CIGO_OSV": "off",
                "CIGO_BLACKLIST_DIR": "/nonexistent/blacklist.d", "CIG_INTERNAL_TRACKER_DIR": "/nonexistent/tracker"})
    cwd = home + "/project"
    os.makedirs(cwd, mode=0o700)
    shutil.copy(scripts + "/bench/cig-tasks.json", cwd)
    shutil.copytree(scripts + "/bench/fixtures", cwd + "/fixtures")
    cases = [(name, scripts + "/orchestrate.cig", args, fixture and f"{cwd}/fixtures/{fixture}") for name, fixture, args in COMMANDS]
else:
    names = [os.path.basename(p)[:-4] for p in sorted(glob.glob(scripts + "/*.cig"))]
    cases = [(name, f"{scripts}/{name}.cig", [], None) for name in names if not name.startswith("startup") and name != "hello"]
cases = [c for c in cases if not only or c[0] in only]
null = os.open("/dev/null", os.O_RDWR)


def one(case, extra):
    """One run: its exit status, CPU time, wall time, and the probe's line."""
    _, script, args, stdin = case
    fin = os.open(stdin, os.O_RDONLY) if stdin else null
    acts = [(os.POSIX_SPAWN_DUP2, fin, 0), (os.POSIX_SPAWN_DUP2, null, 1), (os.POSIX_SPAWN_DUP2, null, 2)]
    if os.path.exists(probe):
        os.truncate(probe, 0)
    began = time.perf_counter_ns()
    pid = os.posix_spawn(cig, [cig, "run", script] + (["--"] + args if args else []), {**env, **extra}, file_actions=acts)
    _, status, used = os.wait4(pid, 0)
    wall = time.perf_counter_ns() - began
    if stdin:
        os.close(fin)
    # a script that starts a cig of its own leaves a line for each: the last is this run's
    said = open(probe).read().splitlines() if os.path.exists(probe) else []
    return os.waitstatus_to_exitcode(status), int((used.ru_utime + used.ru_stime) * 1e9 + .5), wall, said[-1] if said else "\t".join("-" * 10)


os.chdir(cwd)
warmed, use = set(), []
for case in cases:
    if which == "own":
        for _ in range(4):
            last = one(case, {"CIG_WARM": "wait"})
    else:
        if case[1] not in warmed:
            subprocess.run([cig, "cherry", "warm", case[1]], env={**env, "CIG_WARM": "off"}, stdout=subprocess.DEVNULL)
            warmed.add(case[1])
        for _ in range(3):
            last = one(case, {"CIG_WARM": "off"})
    if last[3].endswith("\t1"):
        use.append(case)
if how == "pinned":
    os.sched_setaffinity(0, {4})
load = [subprocess.Popen(["/bin/sh", "-c", "while :; do :; done"]) for _ in range(os.cpu_count())] if how == "busy" else []
try:
    jobs = [(case, path) for case in use for path in ("bytecode", "native") for _ in range(n)]
    random.seed(11)
    random.shuffle(jobs)
    if os.environ.get("IN_A_ROW"):
        jobs.sort(key=lambda job: use.index(job[0]))
    with open(out, "w") as rows:
        rows.write("case\tpath\torder\texit\tcpu_ns\twall_ns\topen_ns\tstart_ns\tend_ns\trun_wall_ns\tsteps\tcore_a\tcore_b\tspin_a\tspin_b\tnative\n")
        for at, (case, path) in enumerate(jobs):
            came = one(case, {"CIG_WARM": "off", **({"CIG_NATIVE": "0"} if path == "bytecode" else {})})
            rows.write("\t".join(map(str, (case[0], path, at) + came)) + "\n")
finally:
    for p in load:
        p.kill()
    shutil.rmtree(home, ignore_errors=True)
