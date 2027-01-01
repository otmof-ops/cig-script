#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""measure.py: the timed part of the field (issue #388). Called by field.py; SPEC.md part B is its definition.

One session on one machine: the conditions, every build, every check, then the passes. In a pass every
(side, program) pair is measured once, in a shuffled order: a first run and a second run from outside, and
the rounds inside one process. After the first passes, the look, a side that can't be the best of its tier
in what a start reads gets no more such starts (SPEC.md B1). Every start goes through `launch` (launch.c), on all
of the machine's fast cores (`--cores`), with exactly the side's environment, and is over when nothing it started runs any more. Rows go to <field>/run/rows/<session>.jsonl, one JSON object a
line, appended and never rewritten. Nothing is measured while the machine is busy or saving power: the
runner says so and waits (`--dry` measures anyway and marks every row).
"""

import datetime
import glob
import hashlib
import json
import os
import random
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

import board
import field as F

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = ("launch", "floor", "known")
ROUND_LINE = re.compile(r"(?:info: )?round (\d+) (\d+)")
SAVING = ("low-power", "power-saver")
RAPL = "/sys/class/powercap/intel-rapl:0/energy_uj"
KNOWN_MB = (64, 256)
KNOWN_MS = 100          # how long the second process of the known run burns a processor after the first one's end
KNOWN_OFF = 2           # percent the memory reading may be off the known amount
BUSY_MOST = 0.5         # of one processor, over the whole machine
CORE_BUSY_MOST = 0.05   # of the pinned core
OUT = 2                 # after the look: out of the running where the smallest value is over this times the best's largest
# What each start reads that is judged.
STARTS = {"first": ("first", "peak", "energy"), "short": ("short",), "piped": ("piped",), "rounds": ("warmed",)}
REPORT = ("wall_ns", "user_us", "sys_us", "own_kb", "minor_faults", "major_faults", "status",
          "instructions", "cycles", "cache_misses", "branch_misses", "energy_before", "energy_after",
          "after_ns", "tree_kb", "processes", "ended")
LEFT_MOST = 60          # seconds that what a program leaves running gets before it's ended
# A container goes on when the kernel ends one of its processes for want of memory; systemd by itself would end the rest.
LIMITED = "systemd-run --user --scope --quiet --collect -p MemoryMax={mb}M -p MemorySwapMax=0 -p OOMPolicy=continue --"
SLOWER_MOST = 20        # under a limit a start is given up when it takes this many times what it takes without one


class Stop(Exception):
    """The session ends here, with what it has."""

    def __init__(self, status, words):
        super().__init__(words)
        self.status = status


def utc():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def cpu_list(text):
    """"0-5,8" as [0, 1, 2, 3, 4, 5, 8]."""
    cpus = []
    for part in text.strip().split(","):
        if part:
            low, _, high = part.partition("-")
            cpus += range(int(low), int(high or low) + 1)
    return cpus


def cpu_text(cpus):
    """[0, 1, 2, 3, 4, 5, 8] as "0-5,8"."""
    parts = []
    for c in sorted(cpus):
        if parts and c == parts[-1][1] + 1:
            parts[-1][1] = c
        else:
            parts.append([c, c])
    return ",".join(str(low) if low == high else f"{low}-{high}" for low, high in parts)


def placed(asked, cores, kind):
    """(processors every program gets, how they're known, what the machine's class says of it) for `--cores`: all of the
    fast ones, as a program has them that somebody starts; one of them, a view of its own; or a list."""
    if asked == "fast":
        return cores, kind, ""
    if asked == "one":
        return cores[-1:], kind, ", one core" if len(cores) > 1 else ""
    if not re.fullmatch(r"\d+(-\d+)?(,\d+(-\d+)?)*", asked):
        raise F.Refuse(f"--cores is `fast`, `one` or a list such as 0-3,8, not `{asked}`")
    chosen = sorted(set(cpu_list(asked)))
    if not set(chosen) <= set(cores) and kind != "all cores alike":
        kind = "chosen by --cores, not all of them fast"
    return chosen, kind, ", one core" if len(chosen) == 1 else f", cores {cpu_text(chosen)}"


def reachable():
    """The processors this process can be put on. Those it may use just now can be fewer: somebody started it on
    a few of them (taskset), and it can leave those. A cpuset it can't."""
    now, got = os.sched_getaffinity(0), []
    for c in cpu_list(read("/sys/devices/system/cpu/online")) or sorted(now):
        try:
            os.sched_setaffinity(0, {c})
            got.append(c)
        except OSError:
            continue
    os.sched_setaffinity(0, now)
    return got


SLOW = "slow: none of the machine's performance cores can be used"


def performance_cores(sys_root="/sys", can=None):
    """The machine's performance cores among those this process can be put on, and how they are known."""
    allowed = sorted(reachable() if can is None else can)
    names = cpu_list(read(f"{sys_root}/devices/cpu_core/cpus"))
    named = [c for c in names if c in allowed]
    if named:
        return named, "performance (cpu_core)"
    if names:
        return allowed, SLOW
    capacity = {c: int(text) for c in allowed
                if (text := read(f"{sys_root}/devices/system/cpu/cpu{c}/cpu_capacity").strip()).isdigit()}
    if capacity and len(set(capacity.values())) > 1:
        top = max(capacity.values())
        return [c for c in allowed if capacity.get(c) == top], "performance (largest cpu_capacity)"
    return allowed, "all cores alike"


def interfaces(proc_root="/proc"):
    """The network interfaces of this process's own namespace. /proc/net/dev is read, not /sys/class/net:
    sysfs shows the namespace it was mounted in, which is the machine's."""
    return sorted(line.split(":")[0].strip() for line in read(f"{proc_root}/net/dev").splitlines()[2:] if ":" in line)


def absent(field, here, asked):
    """Every side of the field that this session doesn't measure, as [table, name, why]: a rival who isn't there can't
    win, so the board has to say it."""
    out = []
    for name, table in sorted(field.tables.items()):
        if "mode" in table and "ours" not in table and name not in here:
            why = "not asked for" if asked and name not in asked else field.left_out(name) or "not installed"
            out.append([name, table.get("name", name), why])
    return out


def limited(mb):
    """What puts a program and everything it starts under one memory limit, page cache and all: a cgroup without swap.
    CIG_FIELD_LIMIT is another way to do that, with `{mb}` in it, for a machine whose users have no systemd of their own."""
    if mb is None:
        return []
    text = os.environ.get("CIG_FIELD_LIMIT") or LIMITED
    if "{mb}" not in text:
        raise F.Refuse("CIG_FIELD_LIMIT doesn't say where the limit goes: it wants `{mb}` in it")
    return [word.replace("{mb}", str(mb)) for word in shlex.split(text)]


def network_wrap():
    """The command that makes the session's one network namespace: CIG_FIELD_NO_NETWORK, or unshare as
    this user (the user keeps its number inside, so homes and files are its own)."""
    given = os.environ.get("CIG_FIELD_NO_NETWORK")
    if given:
        return shlex.split(given)
    return ["unshare", "--user", f"--map-user={os.getuid()}", f"--map-group={os.getgid()}", "--net", "--"]


def weigh(path):
    """Bytes of a file or a tree by st_size; a file linked twice counts once. None where there is nothing."""
    if not os.path.lexists(path):
        return None
    if not os.path.isdir(path) or os.path.islink(path):
        return os.stat(path).st_size
    seen, total = set(), 0
    for base, _, leaves in os.walk(path):
        for leaf in leaves:
            st = os.lstat(os.path.join(base, leaf))
            if (st.st_dev, st.st_ino) not in seen:
                seen.add((st.st_dev, st.st_ino))
                total += st.st_size
    return total


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        h.update(f.read())
    return h.hexdigest()


def stat_ticks():
    """Per processor: (busy ticks, all ticks) from /proc/stat."""
    ticks = {}
    for line in read("/proc/stat").splitlines():
        word = line.split()
        if word and word[0].startswith("cpu") and word[0] != "cpu":
            n = [int(x) for x in word[1:9]]
            ticks[int(word[0][3:])] = (sum(n) - n[3] - n[4], sum(n))
    return ticks


def parse_rounds(err, asked):
    """The rounds of a start's standard error, in nanoseconds, or (None, why). Nothing else may be there."""
    rounds = []
    for line in err.splitlines():
        m = ROUND_LINE.fullmatch(line)
        if m is None:
            return None, f"standard error has a line that is no round: {line[:200]!r}"
        if int(m.group(1)) != len(rounds) + 1:
            return None, f"round {m.group(1)} where round {len(rounds) + 1} was due"
        rounds.append(int(m.group(2)))
    if len(rounds) != asked:
        return None, f"{len(rounds)} rounds on standard error, {asked} asked"
    return rounds, None


class Session:
    def __init__(self, field, suites, a, sides, programs, parts):
        self.field, self.suites, self.a = field, suites, a
        self.sides, self.programs = sides, programs         # [(table, mode)], [(suite, program)]
        cores, self.core_kind = performance_cores()
        if self.core_kind == SLOW and not a.dry:
            raise F.Refuse("this machine has performance cores, and this process can't be put on any of them: "
                            "a cpuset keeps it on others. A measurement on a slow core says so with --dry")
        cores, self.core_kind, view = placed(a.cores, cores, self.core_kind)
        self.machine = (a.machine or f"{field.arch.replace('_', '-')} machine") + view
        timed = {"measure", "limits"} & set(parts)
        self.dry = bool(a.dry) or not timed     # a check alone waits for nothing and times nothing
        self.why_dry = [] if timed else ["a check, not a measurement"]
        stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        self.name = a.session or f"{re.sub(r'[^a-z0-9]+', '-', self.machine.lower()).strip('-')}-{stamp}"
        folder = os.path.join(field.root, "run", getattr(a, "rows_in", "rows"))
        os.makedirs(folder, exist_ok=True)
        self.path = os.path.join(folder, self.name + ".jsonl")
        self.got = {}            # (suite, program, table, mode) -> dimension -> pass -> value
        self.done_passes = self.passes_in_file()
        self.rows = open(self.path, "a", encoding="utf-8")
        self.runs = os.path.join(field.root, "run", "launch")
        self.places = os.path.join(field.root, "run", "place")
        self.edits = os.path.join(field.root, "run", "edit")
        for folder in (self.runs, self.places):
            shutil.rmtree(folder, ignore_errors=True)
            os.makedirs(folder)
        self.cores = cores
        self.before = os.sched_getaffinity(0)
        others = set(reachable()) - set(self.cores)
        if others:               # this process keeps off the measured cores, and the launcher's watching thread with it
            os.sched_setaffinity(0, others)
        self.network = "none" if interfaces() in ([], ["lo"]) else "open"
        self.busy = None
        self.built = {}          # (table, mode, program file) -> why it failed, or None
        self.checked = {}        # (table, mode, suite, program) -> True where it may be measured
        self.said = {}           # (table, mode) -> why it isn't what its table says, or None
        self.files = {}          # suite -> the folder with the files that its programs read
        self.versions = {}       # (table, mode, program file) -> [(sum, a copy)] of its builds that differ
        self.floor_kb = None
        self.rng = random.Random(str(a.seed))
        self.tools = self.build_tools()
        self.counters = None     # known after the first start
        self.energy = os.access(RAPL, os.R_OK)

    # ---- rows

    def passes_in_file(self):
        """The passes an earlier session of this name finished: a resumed session goes on after them, and
        knows from their rows who is out of the running."""
        done, rows = 0, [json.loads(line) for line in read(self.path).splitlines()]
        for row in rows:
            if row.get("part") == "pass":
                done = max(done, row["pass"])
        for row in rows:
            if row.get("part") == "time" and row.get("status") == "ok" and row["pass"] <= done:
                self.keep(row)
        return done

    def keep(self, row):
        """What one start read, by dimension and pass: what the look goes by."""
        name = second_name({"name": row["mode"], "again": row.get("again")})
        mine = self.got.setdefault((row["suite"], row["program"], row["language"], name), {})
        read_now = {}
        if row["reading"] == "first":
            read_now = {"first": row["wall_ns"], "peak": row["peak_kb"], "energy": row.get("energy_uj")}
        elif row["reading"] in ("short", "piped"):
            read_now = {row["reading"]: row["wall_ns"]}
        elif row["reading"] == "rounds":
            read_now = {"warmed": board.settle(row["rounds_ns"])[2]}
        for dim, value in read_now.items():
            if value is not None:
                mine.setdefault(dim, {})[row["pass"]] = value

    def going_on(self, unit):
        """The starts a side still gets for a program after the look: those that read something it could
        still be the best of its tier in. cig's own sides get every one, those of a tier that none of them is held
        against none."""
        s, p, n, m = unit
        tier = self.field.tables[n].get("tier")
        if tier == "ours":
            return set(STARTS)
        if tier not in {t.get(word) for t in self.field.tables.values() for word in ("bar", "beside")}:
            return set()
        look = self.a.look
        seen = {}                # dimension -> [(values of the look, table, mode)] of the tier
        for (suite, prog, table, mode), dims in self.got.items():
            if (suite, prog) == (s, p) and self.field.tables[table].get("tier") == tier and not mode.endswith("="):
                for dim, by_pass in dims.items():
                    values = [v for number, v in by_pass.items() if number <= look]
                    if values:
                        seen.setdefault(dim, []).append((values, table, mode))
        goes = set()
        for start, dims in STARTS.items():
            for dim in dims:
                sides = seen.get(dim, [])
                mine = next((v for v, table, mode in sides if (table, mode) == (n, m["name"])), None)
                if mine is None:
                    continue
                best = min(sides, key=lambda one: (board.median(one[0]), one[1], one[2]))[0]
                if min(mine) <= OUT * max(best):
                    goes.add(start)
        return goes

    def row(self, part, **values):
        row = {"part": part, "at": utc(), "session": self.name, "machine": self.machine, "profile": F_profile(),
               "load": float(read("/proc/loadavg").split()[0] or 0), "busy": self.busy, "cores": cpu_text(self.cores),
               "core_kind": self.core_kind, "clocksource": clocksource(), "network": self.network,
               "dry": self.dry, **values}
        if self.dry:
            row["why_dry"] = "; ".join(self.why_dry) or "asked for with --dry"
        self.rows.write(json.dumps(row, sort_keys=True) + "\n")
        self.rows.flush()
        return row

    def unit(self, suite, prog, name, mode):
        t = self.field.tables[name]
        return {"suite": suite, "kind": self.suites[suite].kind, "program": prog, "language": name,
                "name": t.get("name", name), "mode": mode["name"], "tier": t.get("tier"), "bar": t.get("bar"), "beside": t.get("beside"),
                "judged": mode.get("judged"), "version": self.field.version(name), "size": self.a.size,
                "extra": bool(self.suites[suite].programs[prog]["extra"]), **({"again": True} if mode.get("again") else {})}

    # ---- the launcher

    def build_tools(self):
        """launch, floor and known, by the machine's C compiler: static where it can link so (a small
        parent leaves a small floor under every memory reading)."""
        cc = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        if cc is None:
            raise F.Refuse("measuring needs a C compiler (cc, gcc or clang) for its launcher: none is on PATH")
        folder = os.path.join(self.field.root, "bin", "field-tools")
        os.makedirs(folder, exist_ok=True)
        tools = {}
        for name in TOOLS:
            src, exe = os.path.join(HERE, name + ".c"), os.path.join(folder, name)
            for flags in (["-static"], []):
                got = subprocess.run([cc, "-O2", "-pthread", *flags, "-o", exe, src], capture_output=True, text=True)
                if got.returncode == 0:
                    break
            else:
                raise F.Refuse(f"{cc} could not build {name}.c: {got.stderr.strip()[-400:]}")
            tools[name] = exe
        return tools

    def launch(self, cmd, env, tag, seconds, count=1, cwd=None, memory=True, limit=None, given=None, piped=False):
        """`cmd` through the ceiling (CIG_FIELD_UNDER) and the launcher. Returns (reports, out, err, why):
        one report a run, the files' text, and why there is no report where there is none. Without `memory` nobody
        looks at what the processes of a run hold together: a start whose memory isn't read runs undisturbed.
        `limit` is the megabytes that the launcher and all of the run get together, `given` a file for standard input.
        `piped` standard output goes into a pipe that the launcher reads, and otherwise into a file."""
        base = os.path.join(self.runs, tag)
        out, err, report = base + ".out", base + ".err", base + ".report"
        for path in (out, err, report):
            if os.path.lexists(path):
                os.remove(path)
        argv = [*F.under(), *limited(limit), self.tools["launch"], "-c", cpu_text(self.cores), "-o", out, "-e", err, "-r", report,
                "-n", str(count), "-t", str(seconds), "-w", str(LEFT_MOST), "-p", *(["-m"] if memory else [])]
        if given:
            argv += ["-i", given]
        if piped:
            argv += ["-R"]
        if self.energy:
            argv += ["-j", RAPL]
        for key, value in env.items():
            argv += ["-E", f"{key}={value}"]
        why, warm = None, heat()
        proc = subprocess.Popen([*argv, "--", *cmd], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, cwd=cwd, start_new_session=True)
        try:
            _, said = proc.communicate(timeout=count * (seconds + LEFT_MOST) + 30)     # the launcher ends a run itself
            if proc.returncode != 0:
                why = f"the launcher ended with status {proc.returncode}: {said.decode(errors='replace').strip()[-300:]}"
        except subprocess.TimeoutExpired:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.communicate()
            why = f"no end after {seconds} s"
        reports = []
        for line in read(report).splitlines():
            n = [int(x) for x in line.split("\t")]
            r = dict(zip(REPORT, n))
            before, after = r.pop("energy_before"), r.pop("energy_after")
            if r.pop("ended") == 1:
                return [], read(out), read(err), f"no end after {seconds} s"
            r["cpu_us"] = r["user_us"] + r["sys_us"]
            r["heat_c"] = warm
            # Cycles are counted in user mode, so the clock is that over the time in user mode.
            r["mhz"] = clock(r["cycles"], r["user_us"])
            # A program that is one process has the kernel's own figure. Where there were several at a time, what they
            # held together counts, unless one of them alone once held more.
            r["peak_kb"] = max(r["own_kb"], r["tree_kb"]) if r["processes"] > 1 else r["own_kb"]
            r["left_too_long"] = r["after_ns"] > LEFT_MOST * 10 ** 9
            r["counters"] = "read" if r["instructions"] >= 0 else "not readable"
            for key in ("instructions", "cycles", "cache_misses", "branch_misses"):
                r[key] = r[key] if r[key] >= 0 else None
            if before >= 0 and after >= 0:      # the counter starts over at its range's end
                span = int(read(os.path.dirname(RAPL) + "/max_energy_range_uj").strip() or 0)
                r["energy_uj"], r["energy"] = (after - before) % span if after < before and span else after - before, "read"
            else:
                r["energy_uj"], r["energy"] = None, "not readable"
            reports.append(r)
        if not reports and why is None:
            why = "the launcher wrote no report"
        return reports, read(out), read(err), why

    # ---- the machine

    def quiet(self):
        """Waits until the machine is neither busy nor saving power (SPEC.md B6). A dry run does not wait."""
        waited = 0
        while True:
            before = stat_ticks()
            time.sleep(0.1)
            after = stat_ticks()
            share = {c: (after[c][0] - before[c][0]) / max(1, after[c][1] - before[c][1]) for c in after if c in before}
            self.busy = round(sum(share.values()), 2)
            why = []
            if F_profile() in SAVING:
                why.append(f"the machine is saving power (profile {F_profile()})")
            if self.busy > BUSY_MOST:
                why.append(f"the machine is busy ({self.busy} of a processor in use)")
            elif sum(share.get(c, 0) for c in self.cores) > CORE_BUSY_MOST * len(self.cores):
                why.append(f"the measured cores ({cpu_text(self.cores)}) are busy")
            if not why:
                return
            if self.dry:
                for w in why:
                    w = w.split(" (")[0]
                    if w not in self.why_dry:
                        self.why_dry.append(w)
                return
            if waited >= self.a.wait_most:
                raise Stop(3, f"{'; '.join(why)}, and stayed so for {waited} s: nothing more is measured")
            F.say(f"measure: {'; '.join(why)}: nothing is measured now, looking again in 15 s")
            time.sleep(15)
            waited += 15

    def conditions(self, parts):
        cpu = next((line.split(":", 1)[1].strip() for line in read("/proc/cpuinfo").splitlines()
                    if line.startswith(("model name", "CPU part"))), None)
        versions = {name: self.field.version(name) for name in sorted({s[0] for s in self.sides})}
        scripts = {leaf: sha256(os.path.join(HERE, leaf))
                   for leaf in ("field.py", "measure.py", "board.py", "check_board.py", "launch.c")
                   if os.path.exists(os.path.join(HERE, leaf))}
        self.row("conditions", parts=parts, arch=self.field.arch, cpu=cpu, processors=os.cpu_count(),
                 kernel=os.uname().release, python=sys.version.split()[0],
                 performance_cores=cpu_text(performance_cores()[0]),
                 siblings=sorted({read(f"/sys/devices/system/cpu/cpu{c}/topology/thread_siblings_list").strip() for c in self.cores}),
                 governor=sorted({read(f"/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_governor").strip() for c in self.cores}),
                 aslr=read("/proc/sys/kernel/randomize_va_space").strip(),
                 perf_event_paranoid=read("/proc/sys/kernel/perf_event_paranoid").strip(),
                 energy="read" if self.energy else "not readable", under=F.under(), seed=str(self.a.seed),
                 passes=self.a.passes, look=self.a.look, rounds=self.a.rounds, rounds_most=self.a.rounds_most, budget=self.a.budget,
                 size=self.a.size, versions=versions, scripts=scripts,
                 sides=[f"{n} {m['name']}" for n, m in self.sides], absent=self.absent,
                 programs=[f"{s}/{p}" for s, p in self.programs])

    def floor(self):
        """What the launcher itself adds to every reading, and the memory reading held to a known amount."""
        reports, _, _, why = self.launch([self.tools["floor"]], {}, "floor", 60, count=20)
        if why or any(r["status"] != 0 for r in reports):
            raise F.Refuse(f"the floor program did not run: {why or 'status ' + str(reports[0]['status'])}")
        self.counters = reports[0]["counters"]
        for r in reports:
            self.row("floor", **dict(r, status="ok"))
        self.floor_kb = sorted(r["peak_kb"] for r in reports)[len(reports) // 2]
        for mb in KNOWN_MB:
            reports, out, _, why = self.launch([self.tools["known"], str(mb)], {}, "known", 120)
            if why or reports[0]["status"] != 0 or out != f"known {mb}: ok\n":
                raise F.Refuse(f"the program that takes a known amount ({mb} MB) did not run: {why or out[-200:]}")
            off = reports[0]["peak_kb"] - self.floor_kb - mb * 1024
            ok = abs(off) * 100 <= KNOWN_OFF * mb * 1024
            self.row("known", amount_kb=mb * 1024, floor_kb=self.floor_kb, off_kb=off,
                     status="ok" if ok else "wrong", **{k: v for k, v in reports[0].items() if k != "status"})
            if not ok:
                raise F.Refuse(f"the memory reading is not right: a program that takes {mb * 1024} kB reads "
                               f"{reports[0]['peak_kb']} kB over a floor of {self.floor_kb} kB ({off:+} kB). Nothing is measured")
        self.floor_of_two()
        F.say(f"measure: the launcher's floor is {self.floor_kb} kB; the memory reading is right for {', '.join(str(m) for m in KNOWN_MB)} MB; "
              f"counters {self.counters}, energy {'read' if self.energy else 'not readable'}")

    def floor_of_two(self):
        """The readings of several processes held to a known run: two that take KNOWN_MB[0] each at the same time, and
        the second burns a processor for KNOWN_MS after the first has ended (known.c)."""
        mb = KNOWN_MB[0]
        reports, out, _, why = self.launch([self.tools["known"], str(mb), str(KNOWN_MS)], {}, "known", 120)
        if why or reports[0]["status"] != 0 or out != f"known {mb}: ok\n":
            raise F.Refuse(f"the program that starts a second one did not run: {why or out[-200:]}")
        r = reports[0]
        if r["processes"] < 0:
            raise F.Refuse("this kernel doesn't list a process's children (CONFIG_PROC_CHILDREN), so the memory of a "
                           "program that starts others can't be read. Nothing is measured")
        off = r["peak_kb"] - 2 * (self.floor_kb + mb * 1024)
        wrong_ = [say for bad, say in (
            (r["processes"] != 2, f"{r['processes']} processes at a time where there are 2"),
            (abs(off) * 100 > KNOWN_OFF * 2 * mb * 1024, f"{r['peak_kb']} kB for two of {mb * 1024} kB ({off:+} kB)"),
            (r["after_ns"] < KNOWN_MS * 990000, f"over {r['after_ns']} ns after the first one's end, and the second goes on for {KNOWN_MS} ms"),
            (r["cpu_us"] < KNOWN_MS * 500, f"{r['cpu_us']} us of processor time, and the second alone burns {KNOWN_MS} ms")) if bad]
        self.row("known", amount_kb=2 * mb * 1024, floor_kb=2 * self.floor_kb, off_kb=off, status="wrong" if wrong_ else "ok",
                 **{k: v for k, v in r.items() if k != "status"})
        if wrong_:
            raise F.Refuse(f"the reading of two processes is not right: {'; '.join(wrong_)}. Nothing is measured")

    # ---- build and check

    def commands(self, suite, prog, name, mode, rounds=None, at=None, source_at=None, size=None):
        return F.side_commands(self.field, self.suites[suite], prog, name, mode, size or self.a.size, rounds, at, source_at, self.files_of(suite))

    # ---- files that programs read and write (SPEC.md A2)

    def files_of(self, suite):
        """The folder with a suite's files, or None where its programs read none. They're made once a session by the
        suite's own script, from a fixed seed, and lie in memory where the machine has a folder for that: what a disk
        does is no language's."""
        s = self.suites[suite]
        if s.made and suite not in self.files:
            in_memory = os.path.isdir("/dev/shm") and os.access("/dev/shm", os.W_OK)
            folder = tempfile.mkdtemp(prefix="field-", dir="/dev/shm" if in_memory else os.path.join(self.field.root, "run"))
            self.files[suite] = folder
            made = subprocess.run([sys.executable, os.path.join(s.folder, s.made), folder], capture_output=True, text=True)
            if made.returncode:
                raise F.Refuse(f"{suite}/{s.made} made no files: {made.stderr.strip()[-300:]}")
            every = sorted(os.path.join(at, leaf) for at, _, leaves in os.walk(folder) for leaf in leaves)
            whole = hashlib.sha256()
            for path in every:
                whole.update(f"{os.path.relpath(path, folder)} {sha256(path)}\n".encode())
            self.row("files", suite=suite, count=len(every), bytes=sum(os.path.getsize(p) for p in every),
                     sha256=whole.hexdigest(), place="memory" if in_memory else "disk")
        return self.files.get(suite)

    def start(self, suite, prog, c, tag, seconds, **more):
        """One start of a program, as `launch` has it: its folder for what it writes is there and empty, and its
        standard input is the file it's given."""
        files, given = self.files_of(suite), self.suites[suite].programs[prog].get("given")
        if files:
            shutil.rmtree(os.path.join(files, "out"), ignore_errors=True)
            os.makedirs(os.path.join(files, "out"))
            # A fresh home was made and an old one removed just now. Whoever asks the disk to confirm a write would
            # wait for all of that as well, and only a side that promises something asks.
            os.sync()
        return self.launch(c["run"], c["env"], tag, seconds, cwd=c["places"]["home"],
                           given=os.path.join(files, given) if given else None, **more)

    def no_right_run(self, suite, prog, name, status, out, err, rounds=None, size=None):
        """Why a start is not a right run of the program, or None: what it printed, and what it wrote."""
        source = self.field.tables[name].get("source", name)
        s, files = self.suites[suite], self.files_of(suite)
        # What a side tells its user beside the output, where the suite knows it: cig says what a run burned.
        told = s.sides.get(source, {}).get("tells", {}).get(prog)
        if told and re.fullmatch(told, err):
            err = ""
        why = wrong(status, out, err, s.expect(prog, size or self.a.size, files), rounds)
        for name, like in s.programs[prog].get("writes", {}).items():
            why = why or wrote(os.path.join(files, "out", name), os.path.join(files, "expect", like))
        return why

    def copied(self, c):
        """A copy of the program's folder, for a build that can be edited: (the program in it, the file an edit goes to)."""
        whole = c["program"] if os.path.isdir(c["program"]) else os.path.dirname(c["program"])
        shutil.rmtree(self.edits, ignore_errors=True)
        there = os.path.join(self.edits, os.path.basename(whole))
        shutil.copytree(whole, there, symlinks=True)
        program = there if whole == c["program"] else os.path.join(there, os.path.basename(c["program"]))
        return program, os.path.join(there, c["edit"]) if c["edit"] else program

    def build(self, suite, prog, name, mode):
        """Builds a side's program `--builds` times from nothing, and each time once more after an edit (SPEC.md B1), a row
        each; True when the last one from nothing stands: that's the one that is run."""
        c = self.commands(suite, prog, name, mode)
        if c["build"] is None:
            return True
        key = (name, mode["name"], c["places"]["exe"])
        if key not in self.built:
            exe = c["places"]["exe"]
            os.makedirs(os.path.dirname(exe), exist_ok=True)
            self.built[key] = None
            for n in range(1, self.a.builds + 1):
                if os.path.isdir(exe) and not os.path.islink(exe):
                    shutil.rmtree(exe)
                elif os.path.lexists(exe):
                    os.remove(exe)
                self.field.home(name, c["places"], fresh=True)
                program, edited = self.copied(c)
                b = self.commands(suite, prog, name, mode, source_at={"program": program})
                reports, out, err, why = self.launch(b["build"], b["env"], "build", self.a.seconds, cwd=c["places"]["home"])
                if why is None and reports[0]["status"] != 0:
                    why = f"status {reports[0]['status']}: {(err or out).strip()[-400:]}"
                if why is None and not os.path.lexists(exe):
                    why = "the build made no program"
                sum_ = digest(exe) if why is None else None
                if sum_ and sum_ not in {one for one, _ in self.versions.get(key, [])}:
                    apart = f"{exe}.build-{n}"          # other bytes than the ones before: the passes take them by turns
                    shutil.rmtree(apart, ignore_errors=True)
                    os.makedirs(apart)
                    there = os.path.join(apart, os.path.basename(exe))
                    shutil.copytree(exe, there, symlinks=True) if os.path.isdir(exe) else shutil.copy2(exe, there)
                    self.versions.setdefault(key, []).append((sum_, there))
                values = {k: v for k, v in (reports[0] if reports else {}).items() if k != "status"}
                about = dict(self.unit(suite, prog, name, mode), build=n, alone=c["alone"], program_file=os.path.basename(c["program"]))
                self.row("build", **about, reading="cold", status="ok" if why is None else "failed", why=why,
                         bytes=weigh(exe), sha256=sum_, **values)
                if why:
                    self.built[key] = why
                    break
                # What somebody waits for who works on the program: one line more in it, and what the build before left.
                again = exe + ".again"
                with open(edited, "a", encoding="utf-8") as f:
                    f.write(f"\n{c['comment']} edit {n}\n")
                if os.path.isdir(again):
                    shutil.rmtree(again)
                elif os.path.lexists(again):
                    os.remove(again)
                b = self.commands(suite, prog, name, mode, source_at={"program": program, "exe": again})
                reports, out, err, why = self.launch(b["build"], b["env"], "build", self.a.seconds, cwd=c["places"]["home"])
                if why is None and (reports[0]["status"] != 0 or not os.path.lexists(again)):
                    why = f"status {reports[0]['status']}: {(err or out).strip()[-400:]}"
                values = {k: v for k, v in (reports[0] if reports else {}).items() if k != "status"}
                self.row("build", **about, reading="again", status="ok" if why is None else "failed", why=why, **values)
        return self.built[key] is None

    def is_not(self, name, mode):
        """Why a side isn't what its table says it is, or None (SPEC.md A6). It's asked for once a session, on the session's own
        processors and in a home that has seen nothing: a JIT that is off, or that has no processor to compile on, gives the
        right output all the same, and nobody would know."""
        key = (name, mode["name"])
        if key not in self.said:
            self.said[key] = None
            if "asked" in mode:
                places = dict(self.field.places(name, mode["name"]), asks=os.path.join(HERE, "asks"))
                env = self.field.child_env(name, places, mode.get("env"))
                cmd = [F.fill(word, places) for word in mode["asked"]]
                # A side that compiles while it runs may be done before its compiler is, where the machine is busy.
                for times in range(1, 4):
                    self.field.home(name, places, fresh=True)
                    reports, out, err, why = self.launch(cmd, env, "asked", self.a.seconds, cwd=places["home"])
                    answer = (out + err).strip()
                    if why is None and not re.search(mode["answers"], answer):
                        why = f"it isn't what its table says: asked, it answers {answer[-300:]!r}, and not {mode['answers']!r}"
                    if why is None:
                        break
                self.said[key] = why
                self.row("asked", language=name, mode=mode["name"], version=self.field.version(name), command=mode["asked"],
                         wanted=mode["answers"], answer=answer[-2000:], times=times, status="ok" if why is None else "failed", why=why)
        return self.said[key]

    def check(self, suite, prog, name, mode):
        """One start at the measured size, one with two rounds, and where the program has them one of the short job and one
        into a pipe: only a pair that passes all is measured."""
        key = (name, mode["name"], suite, prog)
        why = self.is_not(name, mode) or (None if self.build(suite, prog, name, mode) else "its build failed")
        of = self.suites[suite].programs[prog]
        for rounds, size, piped in ((None, None, False), (2, None, False), (None, "short", False), (None, None, True)):
            if why:
                break
            # A program of whole runs has no rounds, and not every one has a short job or much to say.
            if (rounds and self.suites[suite].kind in F.WHOLE) or (size and size not in of) or (piped and not of.get("piped")):
                continue
            c = self.commands(suite, prog, name, mode, rounds, size=size)
            self.field.home(name, c["places"], fresh=True)
            reports, out, err, why = self.start(suite, prog, c, "check", self.a.seconds, piped=piped)
            if why is None:
                why = self.no_right_run(suite, prog, name, reports[0]["status"], out, err, rounds, size)
        self.checked[key] = why is None
        self.row("check", **self.unit(suite, prog, name, mode), status="ok" if why is None else "failed", why=why)
        return why

    # ---- the passes

    def place(self, c, pad, builds=()):
        """The program at a path of another length (SPEC.md B1): a built program is copied, so its file
        lies in new pages; a script's folder is linked. Returns the places that stand for it. Of `builds` that
        aren't the same bytes the pass has its own."""
        shutil.rmtree(self.places, ignore_errors=True)
        folder = os.path.join(self.places, "p" * pad)
        if c["build"] is not None:
            os.makedirs(folder)
            exe = builds[self.number % len(builds)][1] if builds else c["places"]["exe"]
            there = os.path.join(folder, os.path.basename(exe))
            if os.path.isdir(exe):
                shutil.copytree(exe, there, symlinks=True)
            else:
                shutil.copy2(exe, there)
            return {"exe": there}
        os.makedirs(self.places)
        os.symlink(os.path.dirname(c["program"]), folder)
        return {"program": os.path.join(folder, os.path.basename(c["program"]))}

    def measure(self, number, order, suite, prog, name, mode, starts=tuple(STARTS), look=True):
        """One pair in one pass: first, second, short, piped, rounds, or those of them the look has left. False when it
        may not be measured any more."""
        self.quiet()
        s = self.suites[suite]
        pad = self.rng.randrange(1, 256)
        self.number = number
        first = self.commands(suite, prog, name, mode)
        at = self.place(first, pad, self.versions.get((name, mode["name"], first["places"]["exe"]), ()))
        common = dict(self.unit(suite, prog, name, mode), **{"pass": number}, order=order, pad=pad)
        # The second run is shown and not judged, but in a suite of whole runs: the look reads it often enough.
        outside = [r for r in ("first", "second") if "first" in starts and (r == "first" or look or s.kind in F.WHOLE)]
        outside += ["short"] if "short" in starts and "short" in s.programs[prog] else []
        outside += ["piped"] if "piped" in starts and s.programs[prog].get("piped") else []
        for reading in outside:
            size = "short" if reading == "short" else None
            c = self.commands(suite, prog, name, mode, at=at, size=size)
            self.field.home(name, c["places"], fresh=reading != "second")
            reports, out, err, why = self.start(suite, prog, c, "time", self.a.seconds, piped=reading == "piped")
            if why is None:
                why = self.no_right_run(suite, prog, name, reports[0]["status"], out, err, size=size)
            values = {k: v for k, v in (reports[0] if reports else {}).items() if k != "status"}
            if reading == "second":
                values["home_bytes"] = weigh(c["places"]["home"])
            if size:
                values["args"] = c["args"]
            row = self.row("time", **common, reading=reading, clock="CLOCK_MONOTONIC, by the launcher",
                           status="ok" if why is None else "failed", why=why, **values)
            if why:
                return False
            self.keep(row)
        if s.kind in F.WHOLE or "rounds" not in starts:
            return True
        firsts = self.got[(suite, prog, name, second_name(mode))]["first"]
        first_ns = firsts[number] if number in firsts else board.median(list(firsts.values()))
        asked = self.a.rounds
        if first_ns * asked > self.a.budget * 10 ** 9:
            asked = max(5 if look else 10, self.a.budget * 10 ** 9 // first_ns)
        most = max(asked, self.a.rounds_most * asked // self.a.rounds)
        attempt = 0
        while True:
            attempt += 1
            c = self.commands(suite, prog, name, mode, rounds=asked, at=at)
            self.field.home(name, c["places"], fresh=True)
            reports, out, err, why = self.start(suite, prog, c, "time", self.a.seconds, memory=False)
            rounds = None
            if why is None:
                rounds, why = parse_rounds(err, asked)
            if why is None:
                why = self.no_right_run(suite, prog, name, reports[0]["status"], out, "")
            values = {k: v for k, v in (reports[0] if reports else {}).items() if k != "status"}
            cls = board.settle(rounds)[0] if rounds else None
            row = self.row("time", **common, reading="rounds", attempt=attempt, rounds_asked=asked, rounds_ns=rounds,
                           settled=cls, clock="the program's own, inside the process",
                           status="ok" if why is None else "failed", why=why, **values)
            if why:
                return False
            self.keep(row)
            if cls != "never settled" or asked * 2 > most:
                return True
            asked *= 2

    def sizes(self):
        """What each side's runtime and install weigh (SPEC.md B3): bytes by st_size."""
        for name, mode in self.sides:
            t = self.field.tables[self.field.owner(name)]
            prefix = self.field.prefix(name)
            if prefix is None:
                continue
            runtime = None
            if "runtime" in self.field.tables[name] or "runtime" in t:
                leaves = self.field.tables[name].get("runtime") or t["runtime"]
                runtime = sum(weigh(os.path.realpath(os.path.join(prefix, leaf))) or 0 for leaf in leaves)
            if "ours" in t:
                install = sum(weigh(os.path.join(prefix, leaf)) or 0 for leaf in t["ours"])
            else:
                install = None if "system" in t else weigh(prefix)
            mine = self.field.tables[name]
            self.row("size", language=name, name=mine.get("name", name), mode=mode["name"], tier=mine.get("tier"),
                     bar=mine.get("bar"), beside=mine.get("beside"), judged=mode.get("judged"), version=self.field.version(name),
                     runtime_bytes=runtime, install_bytes=install, typed=self.field.typed(name, mode))

    def twins(self, live):
        """What's measured twice, so that the session shows its own noise: for each program the first side of every
        tier that cig's sides are held against. It's the same command at other places of the passes' order."""
        out = []
        tiers = sorted({t.get(word) for t in self.field.tables.values() for word in ("bar", "beside")} - {None})
        for spot in self.programs:
            for tier in tiers:
                first = next((u for u in live if u[:2] == tuple(spot) and self.field.tables[u[2]].get("tier") == tier), None)
                if first:
                    out.append((*first[:3], dict(first[3], again=True)))
        return out if self.a.twice else []

    # ---- the same memory for everybody (SPEC.md B9)

    def limit_holds(self, limits):
        """Each limit held to a program that takes a known amount: three quarters of it fit, five quarters don't."""
        for mb in limits:
            for amount, fits in ((mb * 3 // 4, True), (mb * 5 // 4, False)):
                reports, out, err, why = self.launch([self.tools["known"], str(amount)], {}, "known", 120, limit=mb)
                ran = why is None and reports[0]["status"] == 0 and out == f"known {amount}: ok\n"
                self.row("limit-known", limit_mb=mb, amount_kb=amount * 1024, ran=ran, status="ok" if ran == fits else "wrong")
                if ran != fits:
                    raise F.Refuse(f"the limit of {mb} MB doesn't hold: a program that takes {amount} MB "
                                   f"{'ran' if ran else 'did not run'} under it ({why or err.strip()[-200:] or 'no word of why'}). Nothing is measured")

    def one_limited(self, unit, mb, seconds, **about):
        """A whole first run under `mb` megabytes, or without a limit. Once more where it failed: only what fails twice
        counts as not running. Returns (why it failed, its time)."""
        s, p, n, m = unit
        for attempt in (1, 2):
            self.quiet()
            c = self.commands(s, p, n, m)
            self.field.home(n, c["places"], fresh=True)
            reports, out, err, why = self.start(s, p, c, "limit", seconds, limit=mb)
            if why is None:
                why = self.no_right_run(s, p, n, reports[0]["status"], out, err)
            values = {k: v for k, v in (reports[0] if reports else {}).items() if k != "status"}
            self.row("limit", **self.unit(s, p, n, m), **about, attempt=attempt, limit_mb=mb,
                     status="ok" if why is None else "failed", why=why, **values)
            if why is None:
                return None, values["wall_ns"]
        return why, None

    def under_limits(self, live):
        """Whole first runs without a limit and under each, in passes with an order of their own. What a side can't do
        with so much memory in the first pass isn't asked of it with less."""
        try:
            limits = sorted({int(word) for word in self.a.limits.split(",") if word.strip()}, reverse=True)
        except ValueError:
            limits = []
        if not limits or limits[-1] < 4:
            raise F.Refuse(f"--limits {self.a.limits}: megabytes with commas, at least 4")
        self.limit_holds(limits)
        free, least = {}, {}         # a unit's place in `live` -> its longest time without a limit; the least it's asked with
        for number in range(1, self.a.passes + 1):
            todo = [(at, mb) for at in range(len(live)) for mb in (None, *limits)]
            random.Random(f"{self.a.seed}:limits:{number}").shuffle(todo)
            if number == 1:
                todo.sort(key=lambda one: -(one[1] or 1 << 40))
            done = 0
            for order, (at, mb) in enumerate(todo, 1):
                if (mb or 1 << 40) <= least.get(at, 0):
                    continue
                seconds = self.a.seconds if mb is None else min(self.a.seconds, max(10, SLOWER_MOST * free[at] // 10 ** 9 + 1))
                why, took = self.one_limited(live[at], mb, seconds, **{"pass": number}, order=order)
                done += 1
                if mb is None and took:
                    free[at] = max(free.get(at, 0), took)
                if why and number == 1:
                    least[at] = max(least.get(at, 0), mb or 1 << 40)
            self.row("pass", **{"pass": number}, pairs=done, limits=limits)
            F.say(f"limits: pass {number} of {self.a.passes} done, {done} starts")
        F.say(f"limits: rows are in {self.path}; `limits.py {self.path}` makes a page of them")

    def say_look(self, live, units, goes):
        """What the look came to, a row and a line a program."""
        for s, p in self.programs:
            words = {}
            for u in live:
                if u[:2] == (s, p) and not u[3].get("again"):
                    starts = goes[units.index(u)]
                    what = "out" if not starts else "both" if len(starts) == len(STARTS) else f"{starts.copy().pop()} only"
                    words.setdefault(what, []).append(f"{u[2]} {u[3]['name']}")
            self.row("look", suite=s, program=p, passes=self.a.look, factor=OUT, goes_on=words)
            F.say(f"measure: after the look, {s}/{p}: " + "; ".join(f"{k}: {', '.join(words[k])}" for k in sorted(words)))

    def run(self, parts):
        a = self.a
        F.say(f"measure: session {self.name}, machine class `{self.machine}`, cores {cpu_text(self.cores)} ({self.core_kind}), "
              f"network {self.network}; rows: {self.path}")
        if self.dry and "measure" in parts:
            F.say("measure: DRY RUN, times mean nothing: every row is marked, and so is a board made from them")
        self.quiet()
        self.floor()
        for n, m in self.sides:             # before the conditions are written: the board names from them who isn't on it
            why = self.is_not(n, m)
            if why:
                self.absent = [*self.absent, [n, f"{self.field.tables[n].get('name', n)} {m['name']}", why]]
        self.conditions(parts)
        units = [(s, p, n, m) for s, p in self.programs for n, m in self.sides
                 if self.commands(s, p, n, m) is not None]
        bad = 0
        for s, p, n, m in units:
            why = self.check(s, p, n, m)
            bad += why is not None
            F.say(f"check: {s}/{p} {n} {m['name']} at {a.size}: " + ("ok" if why is None else f"FAILED: {why}"))
        live = [u for u in units if self.checked[(u[2], u[3]["name"], u[0], u[1])]]
        if "limits" in parts:
            self.under_limits(live)
            return 1 if bad else 0
        if "measure" not in parts:
            return 1 if bad else 0
        self.sizes()
        for unit in self.twins(live):       # the first side of each tier, once more under another name
            units.append(unit)
            live.append(unit)
        started = time.monotonic()
        goes = None                         # after the look: a unit's place in `units` -> the starts it still gets
        for number in range(self.done_passes + 1, self.done_passes + a.passes + 1):
            look = not a.look or number <= a.look
            if not look and goes is None:
                goes = {units.index(u): self.going_on((*u[:3], {"name": u[3]["name"]})) for u in live}
                self.say_look(live, units, goes)
            order = [u for u in live if look or goes[units.index(u)]]
            random.Random(f"{a.seed}:{number}").shuffle(order)
            for at, (s, p, n, m) in enumerate(order, 1):
                starts = set(STARTS) if look else goes[units.index((s, p, n, m))]
                if not self.measure(number, at, s, p, n, m, starts, look):
                    live.remove((s, p, n, m))
                    F.say(f"measure: {s}/{p} {n} {m['name']} failed in pass {number} and is measured no more (see the rows)")
            self.row("pass", **{"pass": number}, pairs=len(order))
            F.say(f"measure: pass {number} of {self.done_passes + a.passes} done, {len(order)} pairs, "
                  f"{(time.monotonic() - started) / 60:.1f} min so far")
        shutil.rmtree(self.places, ignore_errors=True)
        F.say(f"measure: rows are in {self.path}")
        return 1 if bad or len(live) < len(units) else 0


def clock(cycles, user_us):
    """The processor's clock over a start in MHz, by its cycles in user mode and its time there. The kernel splits a
    process's time by its ticks, some milliseconds apart, so a short start has none: from 1 to 50 ms this gave
    515 to 8769 MHz on one machine that runs at 3600."""
    return round(cycles / user_us) if cycles > 0 and user_us >= 50_000 else None


def heat(sys_root="/sys"):
    """The processor package's temperature in whole degrees C, or None where no zone says it."""
    for zone in sorted(glob.glob(f"{sys_root}/class/thermal/thermal_zone*")):
        if read(zone + "/type").strip() in ("x86_pkg_temp", "cpu-thermal", "cpu_thermal", "soc-thermal"):
            text = read(zone + "/temp").strip()
            if text.lstrip("-").isdigit():
                return round(int(text) / 1000)
    return None


def digest(path):
    """One sum over a built program, a file or a folder: two builds with the same one are the same bytes."""
    h = hashlib.sha256()
    if not os.path.isdir(path):
        return sha256(path)
    for base, folders, leaves in os.walk(path):
        folders.sort()
        for leaf in sorted(leaves):
            full = os.path.join(base, leaf)
            h.update(f"{os.path.relpath(full, path)}\0{sha256(full)}\n".encode())
    return h.hexdigest()


def second_name(mode):
    """What a side's readings are kept under: a side that's measured twice has two such names."""
    return mode["name"] + ("=" if mode.get("again") else "")


def F_profile():
    """The machine's power profile, or "" where Linux has none."""
    return read("/sys/firmware/acpi/platform_profile").strip()


def clocksource():
    return read("/sys/devices/system/clocksource/clocksource0/current_clocksource").strip()


def wrong(status, out, err, expect, rounds):
    """Why a start is not a right run of the program, or None."""
    if status != 0:
        return f"status {status}, printed {out[-200:]!r} {err.strip()[-300:]}"
    if out != expect:
        at = next((n for n, (a, b) in enumerate(zip(out, expect)) if a != b), min(len(out), len(expect)))
        return (f"printed {out[-200:]!r}, not {expect!r}" if len(expect) < 400 else
                f"printed {out[at:at + 80]!r} at character {at}, not {expect[at:at + 80]!r}")
    if rounds:
        return parse_rounds(err, rounds)[1]
    if err:
        return f"standard error is not empty: {err.strip()[-300:]!r}"
    return None


def wrote(path, like):
    """Why the file at `path` isn't what the one at `like` is, or None. JSON is held to its value: how it's spelled, and
    whether 5 is written 5.0, is each language's own."""
    if not os.path.exists(path):
        return f"it wrote no {os.path.basename(path)}"
    try:
        with open(path, encoding="utf-8") as mine, open(like, encoding="utf-8") as theirs:
            same = json.load(mine) == json.load(theirs) if like.endswith(".json") else mine.read() == theirs.read()
    except ValueError as e:
        return f"{os.path.basename(path)} can't be read: {str(e)[:200]}"
    return None if same else f"{os.path.basename(path)} says something else than {os.path.basename(like)}"


def run(field, suites, a, parts):
    """`field.py check` (parts = ["check"]) and `field.py measure` (["check", "measure"])."""
    if "limits" in parts and a.passes < 5 and not a.dry:
        raise F.Refuse(f"--passes {a.passes}: at least 5 under each limit (--dry for fewer; the page is marked)")
    if a.passes < 11 and "measure" in parts and not a.dry:
        raise F.Refuse(f"--passes {a.passes}: a cell is judged on at least 11 passes (--dry for fewer; its board is marked)")
    if a.rounds < 20 and "measure" in parts and not a.dry:
        raise F.Refuse(f"--rounds {a.rounds}: at least 20 (--dry for fewer)")
    if a.no_network and not a.inside:      # the whole session once more, inside one namespace made once
        wrap = [*network_wrap(), sys.executable, *[w for w in sys.argv if w != "--print"], "--inside"]
        if a.print:
            F.say(shlex.join(wrap))
            return 0
        os.execvp(wrap[0], wrap)
    if a.no_network and interfaces() not in ([], ["lo"]):
        raise F.Refuse(f"--no-network, and this process still sees {', '.join(interfaces())}: nothing is measured")
    sides = []
    for name in field.names(a.language) if a.language else [n for n in field.tables if "mode" in field.tables[n]]:
        why = field.left_out(name)
        if why is None and not field.installed(name):
            why = f"not installed yet: run `field.py build {field.owner(name)}`"
        if why:
            F.say(f"{name}: LEFT OUT: {why}")
            continue
        sides += [(name, mode) for mode in field.tables[name].get("mode", [])]
    programs = F.named(suites, a.only)
    if not sides or not programs:
        raise F.Refuse("nothing to measure: no side is installed, or there is no program")
    for s in {s for s, _ in programs}:
        F.suite_source(field, suites[s], fetch=False)
    session = Session(field, suites, a, sides, programs, parts)
    session.absent = absent(field, {name for name, _ in sides}, a.language)
    try:
        return session.run(parts)
    except Stop as e:
        F.say(f"measure: {e}")
        return e.status
    finally:
        session.rows.close()
        for folder in session.files.values():
            shutil.rmtree(folder, ignore_errors=True)
        os.sched_setaffinity(0, session.before)
