"""cg_all.py SCRATCH [NAME...]: callgrind of each compute program on the bytecode, by function and by machine instruction.

Writes raw/cg-fn.tsv (program, function, own instructions, for every function over 0.05% of the run) and, for each
program, raw/cg-instr-NAME.tsv: every machine instruction of the VM's own functions that ran (function, address in the
file, times it cost: callgrind counts an instruction once each time it runs) and every call made from them (address of
the call, callee, calls, instructions under the call). SCRATCH takes callgrind's own files, which are large.
"""
import collections, os, re, sys
from common import *

scratch = sys.argv[1]
names = sys.argv[2:] or NAMES
VM = re.compile(r"cigscript::vm|cigscript::ops|cigscript::value|cigscript::interp")
venv = {**BYTECODE, "VALGRIND_LIB": VALGRIND + "/libexec/valgrind"}
first = not os.path.exists(os.path.join(HERE, "raw/cg-fn.tsv"))
fn_out = open(os.path.join(HERE, "raw/cg-fn.tsv"), "a")
if first:
    fn_out.write("program\tfunction\tinstructions\n")
for name in names:
    out = os.path.join(scratch, f"cg-{name}.out")
    if os.path.exists(out):
        os.remove(out)
    r = run(["taskset", "-c", os.environ.get("CG_CPU", "3"), VALGRIND + "/bin/valgrind", "--tool=callgrind", "--dump-instr=yes",
             "--compress-pos=no", "--compress-strings=no", f"--callgrind-out-file={out}", CIG, "run", PROGRAMS[name]], venv)
    assert r.stdout == expect(name), (name, r.stderr[-500:])
    own = collections.Counter()
    rows = collections.defaultdict(lambda: (0, 0))
    fn = None
    call = None
    load = 0
    for line in open(out):
        if line.startswith("fn="):
            fn = line[3:].strip()
        elif line.startswith("cfn="):
            call = [line[4:].strip(), 0]
        elif line.startswith("calls="):
            call[1] = int(line.split()[0][6:])
        elif line.startswith("0x") and fn is not None:
            f = line.split()
            addr, cost = f[0], int(f[-1])      # positions are "instr line": the address, a line (0 without debug data), the cost
            if call is not None:
                if VM.search(fn):
                    k = (fn, addr, "call", call[0])
                    rows[k] = (rows[k][0] + call[1], rows[k][1] + cost)
                call = None
            else:
                own[fn] += cost
                if VM.search(fn):
                    k = (fn, addr, "own", "")
                    rows[k] = (rows[k][0] + cost, rows[k][1] + cost)
    total = sum(own.values())
    for f, c in own.most_common():
        if c * 2000 >= total:
            fn_out.write(f"{name}\t{f}\t{c}\n")
    fn_out.write(f"{name}\tTOTAL\t{total}\n")
    fn_out.flush()
    with open(os.path.join(HERE, f"raw/cg-instr-{name}.tsv"), "w") as f:
        f.write("function\taddress\tkind\tcallee\ttimes\tinstructions\n")
        for k, v in sorted(rows.items()):
            f.write("\t".join(map(str, k + v)) + "\n")
    os.remove(out)
    print(name, total, len(rows), flush=True)
