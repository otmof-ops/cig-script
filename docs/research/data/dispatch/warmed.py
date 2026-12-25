"""warmed.py OUT.tsv HOME [SECONDS]: where a warmed run's cycles go, a compute program.

In a scratch home of its own (HOME; it is made here, and warming keeps native code in it) each program is run six times
with CIG_WARM=wait, so its native code exists, then over and over for SECONDS (default 1.5) under `perf record -F 999
-e cpu_core/cycles/` with CIG_WARM=off. Every sample is put in one kind by its symbol:
native (the program's machine code), edge (the runtime's functions machine code calls), bytecode (the VM's own
functions), making (lists, maps, closures made), memory (the allocator, copies, drops), tables (shapes and hash tables),
library (builtins and what they call), kernel, start (the rest: process start and what has no symbol).
The kinds are those of the measurement of 2026-12-24, so the two can be set side by side.
"""
import collections, os, re, subprocess, sys, time
from common import *

out_path, W = sys.argv[1], sys.argv[2]
sec = float(sys.argv[3]) if len(sys.argv) > 3 else 1.5
G = os.path.dirname(CIG)
E = {"PATH": G + ":/usr/bin:/bin", "HOME": W, "CIGSCRIPT_HOME": W + "/c", "CIG_SEAL_KEY": "file", "CIG_REPORTS": "never",
     "CIG_DOCTOR": "0", "NO_COLOR": "1", "CIG_BACKEND": "own", "CIG_MAX_STEPS": "0"}
KINDS = ["native", "edge", "bytecode", "making", "memory", "tables", "library", "kernel", "start"]


def kind(sym, dso):
    if "cig-native" in dso or "cig-native" in sym: return "native"
    if "_start_c" in sym or "_dlstart" in sym: return "start"
    if dso.startswith("[k") or "kernel" in dso: return "kernel"
    if re.search(r"host_look|cig_native::loader|BodyHost|vm::body|enter_body|::native::", sym): return "edge"
    if re.search(r"mi_|drop_glue|drop_slow|RawVec|alloc::alloc|memcpy|memmove|memset|finish_grow|let_go|__rust", sym): return "memory"
    if re.search(r"fast_mapof|fast_listof|fast_closure", sym): return "making"
    if re.search(r"^<?<?cigscript::vm|cigscript::vm::|cigscript::ops|cigscript::value", sym) and not re.search("feedback", sym): return "bytecode"
    if re.search(r"cigscript::shape|hashbrown|indexmap|Entries", sym): return "tables"
    if re.search(r"cigscript::stdlib|serde|core::str|core::fmt|alloc::str|memchr|memcmp|core::num|ryu|itoa|sort", sym): return "library"
    return "start"


os.makedirs(W + "/c", exist_ok=True)
with open(out_path, "w") as out:
    out.write("program\tms\truns\tsamples\t" + "\t".join(KINDS) + "\tunnamed_user\n")
    for name in sys.argv[4:] or NAMES:
        a = [CIG, "run", PROGRAMS[name]]
        for _ in range(6):
            r = subprocess.run(small(envi({**E, "CIG_WARM": "wait"}) + a), stdin=subprocess.DEVNULL, capture_output=True, text=True, cwd=W)
        assert r.stdout == expect(name), (name, r.stderr[-300:])
        ts = []
        for _ in range(3):
            t = time.time()
            subprocess.run(envi({**E, "CIG_WARM": "off"}) + a, stdin=subprocess.DEVNULL, capture_output=True, cwd=W)
            ts.append(time.time() - t)
        one = min(ts)
        n = max(3, int(sec / one))
        loop = f'i=0; while [ $i -lt {n} ]; do {" ".join(a)} > /dev/null 2>&1; i=$((i+1)); done'
        data = W + "/p.data"
        subprocess.run(["sudo", "-n"] + envi({**E, "CIG_WARM": "off"}) + ["taskset", "-c", os.environ.get("WARM_CPU", "3"), "perf", "record",
                        "-q", "-N", "-B", "-F", "999", "-e", "cpu_core/cycles/", "-o", data, "--", LAUNCH, str(os.getuid()), str(os.getgid()),
                        "/bin/sh", "-c", loop], stdin=subprocess.DEVNULL, capture_output=True, cwd=W)
        subprocess.run(["sudo", "-n", "chown", str(os.getuid()), data], check=True)
        text = subprocess.run(["perf", "script", "-i", data, "-F", "comm,ip,sym,dso"], capture_output=True, text=True).stdout
        C = collections.Counter()
        unnamed = 0
        for line in text.splitlines():
            m = re.match(r"\s*(.+?)\s+([0-9a-f]+) (.*) \((.*)\)$", line)
            if m and m[1] == "cig":
                user = int(m[2], 16) >> 47 == 0
                k = kind(m[3], m[4]) if user else "kernel"
                C[k] += 1
                if user and m[3].strip() in ("[unknown]", ""):
                    unnamed += 1
        tot = sum(C.values()) or 1
        out.write(f"{name}\t{one * 1e3:.1f}\t{n}\t{tot}\t" + "\t".join(str(C[k]) for k in KINDS) + f"\t{unnamed}\n")
        out.flush()
        print(f"{name:10} {one * 1e3:7.1f} ms  " + " ".join(f"{k} {100 * C[k] / tot:.0f}%" for k in KINDS), flush=True)
        os.remove(data)
