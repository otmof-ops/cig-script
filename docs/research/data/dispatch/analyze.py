"""analyze.py: from raw/edges-NAME.tsv (trace_all.sh) and each program's bytecode listing, the tables the studies quote.

A site of the trace is (table of words, pc). Each table is matched to a function of the listing (`cigcompile build
--emit bc`, whose pcs are the VM's) by the opcodes the trace saw at its pcs, so every site gets the instruction the
function has there, whatever word the fast loop reads for it (a call, a return and an instruction on a captured
variable all read as one word that leaves the loop; two `steps` in a row read as one).

Writes: sites.tsv (program, function, pc, instruction, dispatches), opcodes.tsv (program, instruction, dispatches),
pairs.tsv (program, first, second, times the second ran next after the first in the same function, of which at the next pc),
totals.tsv (program, dispatches, bytecode instructions, tables, tables matched).
"""
import collections, os, re, sys
from common import *

OPS = {}
for m in re.finditer(r"^\s+([A-Z_0-9]+) = 0x([0-9a-fA-F]{2}),", open(os.environ["OPCODES"]).read(), re.M):
    OPS[int(m[2], 16)] = m[1].lower()
LEFT = {"call", "callf", "ret", "tailcall"}


def listing(name):
    r = run([os.environ["CIGCOMPILE"], "build", "--emit", "bc", PROGRAMS[name]], BASE_ENV)
    fns, cur = [], None
    for line in r.stdout.splitlines():
        m = re.match(r"\s*fn (\d+) (.*?) \((\d+) args, (\d+) regs", line)
        if m:
            cur = {"index": len(fns), "name": m[2], "code": {}}
            fns.append(cur)
            continue
        m = re.match(r"\s+(\d{4})\s+(\S+)\s*(.*)$", line)
        if m and cur is not None:
            cur["code"][int(m[1])] = (m[2].replace(".", "_"), m[3])
    return fns


def words_of(fn):
    """What the fast loop's table may hold at each pc: the set of opcode names a trace can show there."""
    code, out = fn["code"], {}
    pcs = sorted(code)
    for i, pc in enumerate(pcs):
        op = code[pc][0]
        wide = i + 1 < len(pcs) and pcs[i + 1] == pc + 2 or (i + 1 == len(pcs) and False)
        can = {op, "tailcall"}                      # itself, or the word that leaves (a call, a return, a captured register)
        if wide:
            can |= {"wide"}
        if op == "steps":
            can |= {"nop"}                          # the first of a pair
        out[pc] = can
    return out


def analyze(name):
    path = os.path.join(HERE, f"raw/edges-{name}.tsv")
    edges = []
    for line in list(open(path))[1:]:
        t0, pc0, w0, t1, pc1, w1, n = line.split()
        edges.append(((int(t0, 16), int(pc0)), (int(t1, 16), int(pc1)), int(w1, 16), int(n)))
    count, word = collections.Counter(), {}
    for s0, s1, w1, n in edges:
        count[s1] += n
        word[s1] = w1
    tables = collections.defaultdict(dict)
    for (t, pc), w in word.items():
        tables[t][pc] = OPS.get(w & 0xff, "?")
    fns = listing(name)
    cans = [words_of(f) for f in fns]
    match = {}
    for t, seen in tables.items():
        fits = [i for i, can in enumerate(cans) if all(pc in can and op in can[pc] for pc, op in seen.items())]
        # A table fits one function, or several that read alike where it was run: take the one not taken yet.
        fits = [i for i in fits if i not in match.values()] or fits
        best = max(fits, key=lambda i: sum(1 for pc, op in seen.items() if op == fns[i]["code"][pc][0]), default=None)
        if best is not None:
            match[t] = best
    site_rows, opc, total, instrs = [], collections.Counter(), 0, 0
    op_at = {}
    for (t, pc), n in count.items():
        total += n
        seen = tables[t][pc]
        if t in match:
            f = fns[match[t]]
            op = f["code"][pc][0]
            if op == "steps" and seen == "nop":
                op = "steps+steps"
            fi = f["index"]
        else:
            op, fi = seen, -1
        op_at[(t, pc)] = op
        opc[op] += n
        instrs += n * (2 if op == "steps+steps" else 1)
        site_rows.append((name, fi, pc, op, n))
    pairs, near = collections.Counter(), collections.Counter()
    for s0, s1, w1, n in edges:
        if s0 not in op_at:
            continue
        a, b = op_at[s0], op_at[s1]
        if s0[0] == s1[0]:
            pairs[(a, b)] += n
            width = 2 if a == "steps+steps" else 1
            if s1[1] == s0[1] + width:
                near[(a, b)] += n
    return site_rows, opc, pairs, near, (name, total, instrs, len(tables), len(match))


if __name__ == "__main__":
    names = sys.argv[1:] or [n for n in NAMES if os.path.exists(os.path.join(HERE, f"raw/edges-{n}.tsv"))]
    S = open(os.path.join(HERE, "sites.tsv"), "w"); S.write("program\tfunction\tpc\tinstruction\tdispatches\n")
    O = open(os.path.join(HERE, "opcodes.tsv"), "w"); O.write("program\tinstruction\tdispatches\tshare\n")
    P = open(os.path.join(HERE, "pairs.tsv"), "w"); P.write("program\tfirst\tsecond\tin_one_function\tat_the_next_pc\n")
    T = open(os.path.join(HERE, "totals.tsv"), "w"); T.write("program\tdispatches\tbytecode_instructions\ttables\tmatched\n")
    for name in names:
        rows, opc, pairs, near, tot = analyze(name)
        for r in sorted(rows, key=lambda r: -r[4]):
            S.write("\t".join(map(str, r)) + "\n")
        for op, n in opc.most_common():
            O.write(f"{name}\t{op}\t{n}\t{n / tot[1]:.4f}\n")
        for (a, b), n in pairs.most_common():
            P.write(f"{name}\t{a}\t{b}\t{n}\t{near[(a, b)]}\n")
        T.write("\t".join(map(str, tot)) + "\n")
        print(*tot, [f"{op} {n / tot[1]:.0%}" for op, n in opc.most_common(6)])
