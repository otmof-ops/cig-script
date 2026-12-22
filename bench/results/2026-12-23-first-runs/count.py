#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""count.py: what a script's first three runs cost, in machine instructions.

    count.py --old CIG --new CIG --repo cig-script=PATH [--repo cig-compile=PATH]
             [--repo cig-orchestrator=PATH] --core N [--rounds 3] [--only TEXT] --out counted.tsv WORK

Every script of scripts.tsv whose repository is given is run three times in a row in a fresh cig home, as a
person runs it (`cig run SCRIPT`, nothing set), on each of the two builds. A home has run one other script
first, so no run pays for making the home. Each run is counted twice over (counted.c), on one performance core,
user and kernel instructions together:

  own   the run's own process, its threads and no process it starts: what the person waits for
  all   the run and everything it starts, a `cig __lower` left behind waited for (CIG_AUTO_LOWER=wait)

and the script's first run on the new build once more on each engine by name (tree, vm). Kept: the least of
ROUNDS homes. WORK is a scratch folder outside the repository, removed at the end. The counter runs under sudo,
since the kernel keeps counting for root on many systems, and drops to the user before the run starts."""
import argparse, os, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--old", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--repo", action="append", default=[], metavar="NAME=PATH")
    p.add_argument("--core", required=True)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--only", default="", help="only the scripts whose group or name holds this")
    p.add_argument("--out", required=True)
    p.add_argument("work")
    a = p.parse_args()
    repos = {k: os.path.abspath(v) for k, v in (r.split("=", 1) for r in a.repo)}
    sides = {"old": os.path.abspath(a.old), "new": os.path.abspath(a.new)}
    work = os.path.abspath(a.work)
    if os.path.exists(work):
        sys.exit("count.py: %s is there already" % work)
    os.makedirs(work, mode=0o700)
    counter = os.path.join(work, "counted")
    subprocess.run(["cc", "-O2", "-o", counter, os.path.join(HERE, "counted.c")], check=True)
    try:
        measure(a, repos, sides, work, counter)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def env_for(home, extra):
    e = {"PATH": "/usr/bin:/bin", "HOME": home, "CIGSCRIPT_HOME": home + "/cig", "XDG_CONFIG_HOME": home + "/.config",
         "XDG_DATA_HOME": home + "/.local/share", "XDG_CACHE_HOME": home + "/.cache", "XDG_STATE_HOME": home + "/.local/state",
         "CIG_SEAL_KEY": "file", "CIG_DOCTOR": "0", "CIG_REPORTS": "never", "NO_COLOR": "1", "TZ": "UTC"}
    e.update(kv.split("=", 1) for kv in extra.split() if "=" in kv)
    return e


def pmu():
    """The number of the performance cores' counters: 0 where every core is of one kind."""
    try:
        with open("/sys/bus/event_source/devices/cpu_core/type") as f:
            return f.read().strip()
    except FileNotFoundError:
        return "0"


def counted(core, counter, how, argv, env, cwd, out):
    """The run's exit code and its instructions, user and kernel: `own` or `all`."""
    cmd = ["sudo", "-n", "env", "-i"] + ["%s=%s" % kv for kv in env.items()] + ["taskset", "-c", core, counter]
    cmd += [str(os.getuid()), str(os.getgid()), how, out, pmu()] + argv
    p = subprocess.run(cmd, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=300)
    if p.returncode == 125:
        sys.exit("count.py: nothing counted for %s: %s" % (argv, p.stderr.decode("utf-8", "replace")[-300:]))
    with open(out) as f:
        user, kernel = map(int, f.read().split())
    return p.returncode, user + kernel


def measure(a, repos, sides, work, counter):
    other, said = work + "/other", work + "/count"
    os.makedirs(other)
    with open(other + "/other.cig", "w") as f:
        f.write('exhale "another script"\n')
    for s, cig in sides.items():
        home = work + "/seed-" + s
        os.makedirs(home, mode=0o700)
        subprocess.run([cig, "run", "--engine", "tree", "other.cig"], env=env_for(home, ""), cwd=other, stdin=subprocess.DEVNULL,
                       stdout=subprocess.DEVNULL, check=True)
    names = ["%s_%s_%d" % (h, s, k) for h in ("own", "all") for s in sides for k in (1, 2, 3)] + ["first_tree", "first_vm"]
    with open(a.out, "w") as out, open(HERE + "/scripts.tsv") as table:
        out.write("\t".join(["set", "group", "script", "bytes", "exit"] + names) + "\n")
        for line in list(table)[1:]:
            kind, group, repo, folder, script, whole, extra = line.rstrip("\n").split("\t")
            if repo not in repos or a.only not in group + "/" + script:
                continue
            source = os.path.join(repos[repo], folder)
            least, code = {}, None

            def fresh(s):
                home, cwd = work + "/home", work + "/cwd"
                shutil.rmtree(home, ignore_errors=True)
                shutil.rmtree(cwd, ignore_errors=True)
                shutil.copytree(work + "/seed-" + s, home, symlinks=True)
                if whole == "folder":
                    shutil.copytree(source, cwd)
                else:
                    os.makedirs(cwd)
                    shutil.copy(os.path.join(source, script), cwd)
                return env_for(home, extra), cwd

            def keep(name, n):
                least[name] = min(least.get(name, n), n)

            for _ in range(a.rounds):
                for how in ("own", "all"):
                    for s, cig in sides.items():
                        env, cwd = fresh(s)
                        if how == "all":
                            env["CIG_AUTO_LOWER"] = "wait"
                        for k in (1, 2, 3):
                            code, n = counted(a.core, counter, how, [cig, "run", script], env, cwd, said)
                            keep("%s_%s_%d" % (how, s, k), n)
                            if how == "own" and s == "old" and k == 2:
                                time.sleep(0.4)  # the lowering it left behind ends
                for engine in ("tree", "vm"):
                    env, cwd = fresh("new")
                    code, n = counted(a.core, counter, "own", [sides["new"], "run", "--engine", engine, script], env, cwd, said)
                    keep("first_" + engine, n)
            size = os.path.getsize(os.path.join(source, script))
            out.write("\t".join(map(str, [kind, group, script, size, code] + [least[n] for n in names])) + "\n")
            out.flush()


main()
