"""misses.py SCRATCH [RUNS [PERIOD]]: where the mispredicted branches of each compute program are, on the bytecode.

Each program is run RUNS times (default 3) under `perf record -e cpu_core/branch-misses/upp -c PERIOD -j any,u` (default
7): a sample each PERIOD misses, with the address of the branch that missed (a precise sample) and the processor's record
of its last taken branches. Where the branch is, is read from the sample's address. Where a missed dispatch jump went is
read from the first record, when that record is of the same jump: a conditional branch that missed by not being taken
has no record, and the first record is then an earlier branch (reading it as the miss put a third of `fannkuch`'s misses
on the dispatch jump, three times what `perf stat` counts for all its indirect jumps; those rows are kept as
raw/misses-first-record.tsv). A sample stands for PERIOD misses.

Writes misses.tsv: program, where (dispatch: the fast loop's one indirect jump; arm: any other branch of the fast loop;
vm: the VM's other functions; other), the arm (for dispatch, the arm jumped to; from arms-map.tsv), kind, misses a run.
"""
import collections, os, re, subprocess, sys
from common import *

scratch = sys.argv[1]
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 3
period = int(sys.argv[3]) if len(sys.argv) > 3 else 7
LOOP = int(os.environ.get("LOOP_AT", "4c9400"), 16)
JUMP = int(os.environ.get("BLOCK_HI", "4c9551"), 16) - LOOP
owner = {}
for line in list(open(os.path.join(HERE, "arms-map.tsv")))[1:]:
    a, arm, _ = line.rstrip("\n").split("\t")
    owner[int(a, 16) - LOOP] = arm
HEAD = re.compile(r"\s*[0-9a-f]+ (\S+?)\+0x([0-9a-f]+)")
ENTRY = re.compile(r"(\S+?)\+0x([0-9a-f]+)/(\S+?)\+0x([0-9a-f]+)/([MP-])/[^/]*/[^/]*/[^/]*/([A-Z_]+)")
data = os.path.join(scratch, "misses.data")
with open(os.path.join(HERE, "misses.tsv"), "w") as out:
    out.write("program\twhere\tarm\tkind\tmisses_a_run\n")
    for name in sys.argv[4:] or NAMES:
        tally = collections.Counter()
        for _ in range(runs):
            cmd = (["sudo", "-n"] + envi(BYTECODE) + ["taskset", "-c", CPU, "perf", "record", "-q", "-N", "-B", "-e",
                   "cpu_core/branch-misses/upp", "-c", str(period), "-j", "any,u", "-o", data, "--", LAUNCH, str(os.getuid()),
                   str(os.getgid()), CIG, "run", PROGRAMS[name]])
            r = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True, text=True, cwd=HOME_DIR)
            assert r.stdout == expect(name), name
            subprocess.run(["sudo", "-n", "chown", str(os.getuid()), data], check=True)
            text = subprocess.run(["perf", "script", "-i", data, "-F", "ip,sym,symoff,brstacksym"], capture_output=True, text=True).stdout
            for line in text.splitlines():
                head = HEAD.match(line)
                if not head:
                    continue
                f, fo = head[1], int(head[2], 16)
                m = ENTRY.search(line[head.end():])
                same = bool(m) and m[1] == f and int(m[2], 16) == fo
                if "run_window" in f and "Plain" in f:
                    if fo == JUMP:
                        tally[("dispatch", owner.get(int(m[4], 16), "?") if same else "?", "IND")] += 1
                    else:
                        tally[("arm", owner.get(fo, "?"), m[6] if same else "not taken")] += 1
                elif "cigscript" in f and "vm" in f:
                    tally[("vm", re.sub(r"<.*?>|::<.*", "", f)[-40:], m[6] if same else "not taken")] += 1
                else:
                    tally[("other", "", m[6] if same else "not taken")] += 1
        for (where, arm, kind), n in sorted(tally.items(), key=lambda kv: -kv[1]):
            out.write(f"{name}\t{where}\t{arm}\t{kind}\t{n * period / runs:.0f}\n")
        tot = sum(tally.values()) * period / runs
        d = sum(n for (w, _, _), n in tally.items() if w == "dispatch") * period / runs
        a = sum(n for (w, _, _), n in tally.items() if w == "arm") * period / runs
        print(f"{name:10} misses {tot:9.0f}  dispatch jump {d:8.0f}  rest of the loop {a:8.0f}", flush=True)
os.remove(data)
