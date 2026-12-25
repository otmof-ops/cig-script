"""figures.py: every table the two studies quote, printed from the rows of this folder (no run is made here)."""
import collections, math, os, statistics as st
HERE = os.path.dirname(os.path.abspath(__file__))
def rows(name):
    lines = [l.rstrip("\n").split("\t") for l in open(os.path.join(HERE, name))]
    return [dict(zip(lines[0], l)) for l in lines[1:]]
def med(file, col):
    by = collections.defaultdict(list)
    for r in rows(file):
        by[r["program"]].append(int(r[col]))
    return {p: st.median(v) for p, v in by.items()}
def gm(xs):
    xs = [x for x in xs if x > 0]
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else 0.0

INS, CYC, BR, MISS = (med("raw/perf-stat.tsv", c) for c in ("instructions", "cycles", "branches", "branch_misses"))
AINS, ACYC, AMISS = (med("raw/perf-stat-atom.tsv", c) for c in ("instructions", "cycles", "branch_misses"))
TOT = {r["program"]: r for r in rows("totals.tsv")}
ALL = [p for p in INS if os.path.exists(os.path.join(HERE, f"raw/cg-instr-{p}.tsv"))]
TRACED = [p for p in ALL if p in TOT]
NAMES = ALL
BLOCK = (0x4c951f, 0x4c9551)
LOOPFN = "<cigscript::vm::Machine<cigscript::vm::Plain>>::run_window"
block, second, jumps = {}, {}, {}
for p in NAMES:
    b = s = j = 0
    for r in rows(f"raw/cg-instr-{p}.tsv"):
        if r["function"] != LOOPFN:
            continue
        a = int(r["address"], 16)
        if r["kind"] == "own" and BLOCK[0] <= a <= BLOCK[1]:
            b += int(r["instructions"])
        if r["kind"] == "own" and a == BLOCK[1]:
            j += int(r["instructions"])
        if r["kind"] == "call" and "second_tier" in r["callee"]:
            s += int(r["times"])
    block[p], second[p], jumps[p] = b, s, j
miss = collections.defaultdict(collections.Counter)
miss_arm = collections.defaultdict(collections.Counter)
for r in rows("misses.tsv"):
    miss[r["program"]][r["where"]] += int(r["misses_a_run"])
    if r["where"] == "dispatch":
        miss_arm[r["program"]][r["arm"]] += int(r["misses_a_run"])
OPC = collections.defaultdict(dict)
for r in rows("opcodes.tsv"):
    OPC[r["program"]][r["instruction"]] = int(r["dispatches"])

print("## D1. A dispatch, a program (bytecode only; perf stat medians of 7; dispatches exact)\n")
print("| program | instructions | dispatches | instructions a dispatch | in the dispatch block | second tier | misses | a 1,000 dispatches | sampled at the dispatch jump, a 1,000 (a floor) | E core, a 1,000 |")
print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
acc = collections.defaultdict(list)
for p in NAMES:
    d = jumps[p]
    assert p not in TOT or int(TOT[p]["dispatches"]) == d, (p, jumps[p])
    sampled = sum(miss[p].values()) or 1
    at = miss[p]["dispatch"]      # as sampled: a floor, since samples are lost; the ceiling is D1b's counted indirect misses
    row = (INS[p] / d, block[p] / INS[p], second[p] / d, 1000 * MISS[p] / d, 1000 * at / d, 1000 * AMISS[p] / d, miss[p]["dispatch"] / sampled)
    for k, v in zip("abcdefg", row):
        acc[k].append(v)
    print(f"| `{p}` | {INS[p] / 1e6:.1f} M | {d:,} | {row[0]:.1f} | {row[1]:.1%} | {row[2]:.1%} | {MISS[p]:,.0f} | {row[3]:.2f} | {row[4]:.2f} | {row[5]:.2f} |")
print(f"| geometric mean | | | {gm(acc['a']):.1f} | {gm(acc['b']):.1%} | | | {gm(acc['d']):.2f} | {gm(acc['e']):.2f} | {gm(acc['f']):.2f} |")
TK = {r["program"]: r for r in rows("raw/taken.tsv")}
print("\n## D1b. Counted, not sampled: indirect jumps and their misses (all of a program's; the dispatch jump is one of them)\n")
print("| program | indirect jumps a dispatch | of them mispredicted | indirect misses a 1,000 dispatches | at 20 cycles each, of cycles | taken branches a dispatch | sampled misses over counted |")
print("|---|---:|---:|---:|---:|---:|---:|")
ib = []
for p in NAMES:
    r = TK[p]; d = jumps[p]; im = int(r["indirect_misses"])
    ib.append((1000 * im / d, 20 * im / CYC[p], int(r["taken"]) / d))
    print(f"| `{p}` | {int(r['indirect']) / d:.2f} | {im / int(r['indirect']):.2%} | {1000 * im / d:.2f} | {20 * im / CYC[p]:.2%} | {int(r['taken']) / d:.1f} | {sum(miss[p].values()) / MISS[p]:.2f} |")
print(f"| geometric mean | | | {gm([x[0] for x in ib]):.2f} | {gm([x[1] for x in ib]):.2%} | {gm([x[2] for x in ib]):.1f} | |")
print(f"indirect misses at 20 cycles, of cycles: most {max(x[1] for x in ib):.2%}; programs under 1%: {sum(1 for x in ib if x[1] < 0.01)} of {len(ib)}")
print(f"\nshare of a program's sampled misses that are at the dispatch jump: min {min(acc['g']):.0%}, median {st.median(acc['g']):.0%}, max {max(acc['g']):.0%}")
print("misses over branches: " + ", ".join(f"{p} {MISS[p] / BR[p]:.3%}" for p in NAMES))
print("\n## D2. Where the dispatch jump misses, by the arm jumped to (share of the program's misses at the jump; top 3)\n")
for p in NAMES:
    t = sum(miss_arm[p].values()) or 1
    print(f"- `{p}`: " + ", ".join(f"{a} {n / t:.0%}" for a, n in miss_arm[p].most_common(3)))

NAMES = TRACED
print("\ntraced: " + ", ".join(TRACED) + "; not traced: " + (", ".join(p for p in ALL if p not in TRACED) or "none"))
print("\n## D3. The instructions dispatched (share of dispatches; top 6 a program)\n")
allops = collections.Counter()
for p in NAMES:
    d = int(TOT[p]["dispatches"])
    for o, n in OPC[p].items():
        allops[o] += n / d
    print(f"- `{p}`: " + ", ".join(f"{o} {n / d:.0%}" for o, n in sorted(OPC[p].items(), key=lambda kv: -kv[1])[:6]))
print("\nmean share over programs: " + ", ".join(f"{o} {v / len(NAMES):.1%}" for o, v in allops.most_common(16)))
steps = {p: (OPC[p].get("steps", 0) + OPC[p].get("steps+steps", 0)) / int(TOT[p]["dispatches"]) for p in NAMES}
print(f"steps and steps+steps, of dispatches: min {min(steps.values()):.0%}, median {st.median(steps.values()):.0%}, max {max(steps.values()):.0%}")
print("steps+steps (already one dispatch for two instructions) saved dispatches: " + ", ".join(f"{p} {OPC[p].get('steps+steps', 0) / (int(TOT[p]['dispatches']) + OPC[p].get('steps+steps', 0)):.0%}" for p in NAMES))

PER = 13   # machine instructions one dispatch costs: the 11 of the block, the jump back to it and the move of the next pc
print(f"\n## D4. Pairs at neighboring pcs (a pair fused saves one dispatch: at most {PER} machine instructions each time it runs)\n")
near = collections.defaultdict(collections.Counter)
for r in rows("pairs.tsv"):
    near[r["program"]][(r["first"], r["second"])] += int(r["at_the_next_pc"])
score = collections.Counter()
for p in NAMES:
    d = int(TOT[p]["dispatches"])
    top = near[p].most_common(3)
    print(f"- `{p}`: " + ", ".join(f"{a} then {b} {n / d:.1%} ({PER * n / INS[p]:.2%} of instructions)" for (a, b), n in top))
    for k, n in near[p].items():
        score[k] += PER * n / INS[p]
print("\nmean over programs of the instructions a pair could save, top 12:")
for (a, b), v in score.most_common(12):
    have = sum(1 for p in NAMES if near[p][(a, b)] * 100 >= int(TOT[p]["dispatches"]))
    print(f"| {a} then {b} | {v / len(NAMES):.2%} | {have} | " + ", ".join(f"{p} {PER * near[p][(a, b)] / INS[p]:.1%}" for p in sorted(NAMES, key=lambda p: -near[p][(a, b)] / INS[p])[:4]) + " |")
best3 = [k for k, _ in score.most_common(3)]
print("\nthe best three together (" + "; ".join(f"{a} then {b}" for a, b in best3) + "), upper bound a program:")
ub = {p: sum(PER * near[p][k] for k in best3) / INS[p] for p in NAMES}
print(", ".join(f"{p} {v:.2%}" for p, v in ub.items()))
print(f"geometric mean of instructions left: {gm([1 - v for v in ub.values()]):.4f}; most {max(ub.values()):.2%}; programs under 1%: {sum(1 for v in ub.values() if v < 0.01)} of {len(ub)}")
print("a program's own best three pairs, upper bound: " + ", ".join(f"{p} {sum(PER * n for _, n in near[p].most_common(3)) / INS[p]:.2%}" for p in NAMES))
fam = {p: sum(n for (a, b), n in near[p].items() if a in ("steps", "steps+steps")) for p in NAMES}
print("every `steps` (single or pair) folded into the instruction after it, upper bound: " + ", ".join(f"{p} {PER * fam[p] / INS[p]:.2%}" for p in NAMES))
print(f"  geometric mean of instructions left {gm([1 - PER * fam[p] / INS[p] for p in NAMES]):.4f}; most {max(PER * fam[p] / INS[p] for p in NAMES):.2%}")
allpairs = {p: sum(near[p].values()) for p in NAMES}
print("every dispatch that follows its neighbor (the bound of all superinstructions together): " + ", ".join(f"{p} {PER * allpairs[p] / INS[p]:.1%}" for p in NAMES))
print("the whole dispatch block, of instructions (the bound of any change of dispatch): geometric mean " + f"{gm([block[p] / INS[p] for p in NAMES]):.1%}, most {max(block[p] / INS[p] for p in NAMES):.1%}")

NAMES = ALL
print("\n## D5. The way into the second tier (callgrind: the second tier's own instructions an entry, and the list forms' second call)\n")
print("| program | first-tier dispatches handed on | second tier's own, an entry | of them on to the list forms | that function's own | list forms' way in at 55 each, of instructions |")
print("|---|---:|---:|---:|---:|---:|")
d5 = []
for p in NAMES:
    own = collections.Counter(); calls = collections.Counter()
    for r in rows(f"raw/cg-instr-{p}.tsv"):
        f = r["function"]
        who = "second" if "second_tier::<[cigscript::value::Value; 512]>" in f else "far" if "far_tier::<[cigscript::value::Value; 512]>" in f else None
        if who and r["kind"] == "own":
            own[who] += int(r["instructions"])
        if who == "second" and r["kind"] == "call" and "far_tier" in r["callee"]:
            calls["far"] += int(r["times"])
    n = second[p]
    if n < 1000:
        continue
    d5.append(55 * calls["far"] / INS[p])
    print(f"| `{p}` | {n:,} | {own['second'] / n:.1f} | {calls['far'] / n:.0%} | {own['far'] / max(calls['far'], 1):.1f} | {55 * calls['far'] / INS[p]:.2%} |")
print(f"most {max(d5):.2%}; programs over 1%: {sum(1 for x in d5 if x > 0.01)}")

NAMES = TRACED
print("\n## S1. Sites that look at a type or a shape (specialize.tsv)\n")
SP = {r["program"]: r for r in rows("specialize.tsv")}
ARITH = ["add", "sub", "mul", "div", "mod", "addk", "subk", "mulk", "divk", "modk", "eq", "lt", "le", "eqk", "ltk", "lek", "eqj", "nej", "ltj", "lej"]
print("| program | dispatches at a recorded site | of those, at a site that saw one | sites | arithmetic and comparisons, of dispatches | saved at most with guards kept (2 each) | with no test at all (8 each) |")
print("|---|---:|---:|---:|---:|---:|---:|")
a1, a2, a3, a4 = [], [], [], []
tl = t1 = 0
for p in NAMES:
    r = SP[p]; d = int(r["dispatches"]); look = int(r["looking"]); one = int(r["looking_saw_one"])
    ar = sum(OPC[p].get(o, 0) for o in ARITH)
    a1.append(look / d); a2.append(one / max(look, 1)); a3.append(2 * ar / INS[p]); a4.append(8 * ar / INS[p]); tl += look; t1 += one
    print(f"| `{p}` | {look / d:.1%} | {one / max(look, 1):.1%} | {r['sites_saw_one']} of {r['sites_looking']} | {ar / d:.1%} | {2 * ar / INS[p]:.2%} | {8 * ar / INS[p]:.2%} |")
print(f"| all | | {t1 / tl:.2%} of {tl:,} | {sum(int(SP[p]['sites_saw_one']) for p in NAMES)} of {sum(int(SP[p]['sites_looking']) for p in NAMES)} | | geometric mean of instructions left {gm([1 - x for x in a3]):.4f}, most {max(a3):.2%} | {gm([1 - x for x in a4]):.4f}, most {max(a4):.2%} |")
for k in ("operands", "field", "call", "method"):
    n = sum(int(SP[p][k]) for p in NAMES); o = sum(int(SP[p][k + "_saw_one"]) for p in NAMES)
    print(f"- {k}: {o:,} of {n:,} dispatches at a site that saw one ({o / max(n, 1):.2%})")
print("sites that saw more than one:")
for r in rows("specialize-sites.tsv"):
    if r["one"] == "0":
        print(f"  - `{r['program']}` fn{r['function']} pc {r['pc']} {r['instruction']} {r['saw']}: {int(r['dispatches']):,} dispatches")

NAMES = ALL
print("\n## S2. A warmed run's cycles (warmed.tsv), percent\n")
K = ["native", "edge", "bytecode", "making", "memory", "tables", "library", "kernel", "start"]
print("| program | " + " | ".join(K) + " | bytecode, of user cycles |")
print("|---|" + "---:|" * (len(K) + 1))
W = {r["program"]: r for r in rows("warmed.tsv")}
over = []
for p in NAMES:
    r = W[p]; t = int(r["samples"]); user = t - int(r["kernel"])
    print(f"| `{p}` | " + " | ".join(f"{100 * int(r[k]) / t:.0f}" for k in K) + f" | {100 * int(r['bytecode']) / max(user, 1):.0f} |")
    over.append((int(r["bytecode"]) / t, p))
print("bytecode over a quarter of all cycles: " + ", ".join(f"{p} {v:.0%}" for v, p in sorted(over, reverse=True) if v > 0.25))
print("arithmetic's share of dispatches in those: " + ", ".join(f"{p} {sum(OPC[p].get(o, 0) for o in ARITH) / int(TOT[p]['dispatches']):.0%}" for v, p in sorted(over, reverse=True) if v > 0.25 and p in TOT))
print("native and edge together: " + ", ".join(f"{p} {(int(W[p]['native']) + int(W[p]['edge'])) / int(W[p]['samples']):.0%}" for p in NAMES))
