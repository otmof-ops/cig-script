"""arms.py DISASSEMBLY BINARY: the machine instructions of the fast loop, by the arm of its dispatch they belong to.

DISASSEMBLY is `objdump -d --no-show-raw-insn` of the one function that holds the loop; BINARY is the file, for its jump
tables. From the dispatch jump's table (one target an opcode byte) every instruction of the function reachable from a
target without passing the dispatch block again is that target's. An instruction reachable from one target alone is
that arm's own; one reachable from several is shared. With callgrind's count of each instruction (raw/cg-instr-NAME.tsv)
that gives, a program: how often each arm was entered, the instructions the arm ran in the loop itself, and the
instructions under the calls it made.

Writes arms-map.tsv (address, the arm or `shared` or `dispatch` or `outside`) and arms.tsv (program, arm, opcodes of the
arm, entries, own instructions, instructions under its calls, per entry).
"""
import collections, os, re, struct, sys
from common import *

DIS, BIN = sys.argv[1], sys.argv[2]
FN = os.environ.get("LOOP_FN", "<cigscript::vm::Machine<cigscript::vm::Plain>>::run_window")
BLOCK = (int(os.environ.get("BLOCK_LO", "4c951f"), 16), int(os.environ.get("BLOCK_HI", "4c9551"), 16))
OPS = {int(m[2], 16): m[1].lower() for m in re.finditer(r"^\s+([A-Z_0-9]+) = 0x([0-9a-fA-F]{2}),", open(os.environ["OPCODES"]).read(), re.M)}

ins = []            # (address, mnemonic, operands)
for line in open(DIS):
    m = re.match(r"\s*([0-9a-f]+):\s+(.*)$", line)
    if m:
        parts = m[2].split(None, 1)
        while parts and parts[0] in ("cs", "ds", "es", "ss", "fs", "gs", "data16", "rex.W", "notrack", "bnd", "lock", "rep", "repz", "repnz"):
            parts = parts[1].split(None, 1) if len(parts) > 1 else []
        if parts:
            ins.append((int(m[1], 16), parts[0], parts[1] if len(parts) > 1 else ""))
addr_index = {a: i for i, (a, _, _) in enumerate(ins)}
lo, hi = ins[0][0], ins[-1][0]

data = open(BIN, "rb").read()
phoff, phentsize, phnum = struct.unpack_from("<Q", data, 0x20)[0], struct.unpack_from("<H", data, 0x36)[0], struct.unpack_from("<H", data, 0x38)[0]
segs = []
for i in range(phnum):
    p_type, _, p_offset, p_vaddr, _, p_filesz = struct.unpack_from("<IIQQQQ", data, phoff + i * phentsize)
    if p_type == 1:
        segs.append((p_vaddr, p_offset, p_filesz))


def rel32(vaddr):
    for v, o, n in segs:
        if v <= vaddr < v + n:
            return struct.unpack_from("<i", data, o + vaddr - v)[0]
    return None


def table_targets(base, limit=256):
    out = []
    for k in range(limit):
        r = rel32(base + 4 * k)
        if r is None or not (lo <= base + r <= hi) or (base + r) not in addr_index:
            break
        out.append(base + r)
    return out


def table_of(i):
    """The table an indirect jump at instruction i goes through: the nearest `lea X(%rip)` before it."""
    for j in range(i - 1, max(i - 12, -1), -1):
        m = re.search(r"#\s*([0-9a-f]+)", ins[j][2])
        if ins[j][1] == "lea" and m:
            return int(m[1], 16)
    return None


succ = {}
for i, (a, mn, ops) in enumerate(ins):
    nxt = ins[i + 1][0] if i + 1 < len(ins) else None
    t = re.match(r"([0-9a-f]+)\b", ops)
    if mn == "jmp" and ops.startswith("*"):
        base = table_of(i)
        succ[a] = sorted(set(table_targets(base))) if base else []
    elif mn == "jmp":
        succ[a] = [int(t[1], 16)] if t and lo <= int(t[1], 16) <= hi else []
    elif mn.startswith("j"):
        succ[a] = ([int(t[1], 16)] if t and lo <= int(t[1], 16) <= hi else []) + ([nxt] if nxt else [])
    elif mn in ("ret", "ud2"):
        succ[a] = []
    else:
        succ[a] = [nxt] if nxt else []

disp_i = addr_index[BLOCK[1]]
top = table_targets(table_of(disp_i))
assert len(top) == 256, len(top)
arms = collections.defaultdict(list)          # target -> opcode names
for byte, t in enumerate(top):
    arms[t].append(OPS.get(byte, f"0x{byte:02x}"))


def label(t):
    names = [n for n in arms[t] if not n.startswith("0x")]
    return "+".join(names) if names and len(arms[t]) < 20 else "other"


reach = collections.defaultdict(set)
for t in arms:
    stack, seen = [t], set()
    while stack:
        a = stack.pop()
        if a in seen or BLOCK[0] <= a <= BLOCK[1]:
            continue
        seen.add(a)
        stack.extend(succ.get(a, []))
    for a in seen:
        reach[a].add(t)
owner = {}
for a, _, _ in ins:
    if BLOCK[0] <= a <= BLOCK[1]:
        owner[a] = "dispatch"
    elif len(reach[a]) == 1:
        owner[a] = label(next(iter(reach[a])))
    elif len(reach[a]) > 1:
        owner[a] = "shared"
    else:
        owner[a] = "outside"
with open(os.path.join(HERE, "arms-map.tsv"), "w") as f:
    f.write("address\tarm\tinstruction\n")
    for a, mn, ops in ins:
        f.write(f"{a:x}\t{owner[a]}\t{mn} {ops.split('<')[0].strip()}\n")
entry = {t: label(t) for t in arms}

with open(os.path.join(HERE, "arms.tsv"), "w") as out:
    out.write("program\tarm\tentries\town\tunder_calls\town_per_entry\tall_per_entry\n")
    for name in NAMES:
        path = os.path.join(HERE, f"raw/cg-instr-{name}.tsv")
        if not os.path.exists(path):
            continue
        own, under, entries = collections.Counter(), collections.Counter(), collections.Counter()
        for line in list(open(path))[1:]:
            fn, addr, kind, callee, times, cost = line.rstrip("\n").split("\t")
            if fn != FN:
                continue
            a = int(addr, 16)
            who = owner.get(a, "outside")
            if kind == "own":
                own[who] += int(cost)
                if a in entry:
                    entries[entry[a]] += int(cost)
            else:
                under[who] += int(cost)
        disp = own["dispatch"]
        for who in sorted(own, key=lambda w: -(own[w] + under[w])):
            n = entries.get(who, 0)
            per = f"{own[who] / n:.2f}\t{(own[who] + under[who]) / n:.2f}" if n else "\t"
            out.write(f"{name}\t{who}\t{n}\t{own[who]}\t{under[who]}\t{per}\n")
print(len(arms), "arms;", sum(1 for a in owner.values() if a == "shared"), "shared instructions of", len(ins))
