#!/usr/bin/env python3
"""Every measured figure of docs/research/calls.md, closures.md, allocation.md
and values.md, from the rows beside this file: `python3 figures.py`.

counted.tsv holds eleven `perf stat` runs a program and size (the least is
kept); callgrind.tsv holds one callgrind run of the same, by function. A cost
a turn is the count at the larger size less the count at the smaller, over
the turns between them, so the start of the process cancels. The cost of an
operation is the turn of the loop that has it less the turn of its base
loop, which is the same loop without it.
"""
import csv
import re
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent

# The loop each program is read against. A program not named here is read
# against `base`.
BASE = {
    "top-c1": "top-base", "callback": "callbackbase", "cellcaller": "cellbase",
    "cellcallee": "plaincallee", "plaincallee": "c1", "tail": "c1", "cup": "cl",
    "mk1": "mkbase1", "mk3": "mkbase3", "own-read": "mkbase1", "own-write": "mkbase1",
    "in-read": "in-base", "in-write": "in-base", "cellonly1": "cellbase",
    "plain-add": "plain-empty", "plain-field": "plain-empty", "plain-mov": "plain-empty",
    "cell-add": "cell-empty", "cell-field": "cell-empty", "cell-mov": "cell-empty",
    "cell-empty": "plain-empty",
}
NO_BASE = {"base", "top-base", "callbackbase", "in-base", "plain-empty"}
FIB_CALLS = 242_785  # fib(25) calls itself 2 * fib(26) - 1 times


def rows(name):
    with open(HERE / name, newline="") as f:
        yield from csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)


def counted():
    got = defaultdict(list)
    for r in rows("counted.tsv"):
        got[(r["program"], int(r["n"]))].append(int(r["ins_u"]))
    return got


def callgrind():
    """By program and size: the run's instructions, and each function's own
    instructions and the times it was called."""
    total, by = {}, defaultdict(dict)
    for r in rows("callgrind.tsv"):
        key = (r["program"], r["n"])
        if r["function"] == "(all)":
            total[key] = int(r["ins"])
        elif not r["function"].startswith("(every"):
            by[key][r["function"]] = (int(r["ins"]), int(r["calls"] or 0))
    return total, by


COUNTED = counted()
CG_ALL, CG_FN = callgrind()


def sizes(program, table):
    return sorted({n for p, n in table if p == program and n != "whole"}, key=int)


def turn(program):
    """Instructions a turn by perf: the least of eleven at each size."""
    lo, hi = sizes(program, COUNTED)[:2]
    return (min(COUNTED[(program, hi)]) - min(COUNTED[(program, lo)])) / (hi - lo)


def cg_turn(program):
    lo, hi = sizes(program, CG_ALL)
    return (CG_ALL[(program, hi)] - CG_ALL[(program, lo)]) / (int(hi) - int(lo))


def by_function(program, base=None, per=None, what=0):
    """A function's own instructions a turn (what=0) or calls a turn
    (what=1) in `program`, less the same in `base`."""
    out = defaultdict(float)
    for prog, sign in ((program, 1), (base, -1)):
        if prog is None:
            continue
        lo, hi = sizes(prog, CG_ALL)
        n = per or (int(hi) - int(lo))
        for f, v in CG_FN[(prog, hi)].items():
            out[f] += sign * v[what] / n
        for f, v in CG_FN[(prog, lo)].items():
            out[f] -= sign * v[what] / n
    return out


def cg_op(program, base=None, per=None):
    """The run's instructions a turn, less the base's: from the (all) rows."""
    out = 0.0
    for prog, sign in ((program, 1), (base, -1)):
        if prog is None:
            continue
        lo, hi = sizes(prog, CG_ALL)
        out += sign * (CG_ALL[(prog, hi)] - CG_ALL[(prog, lo)]) / (per or (int(hi) - int(lo)))
    return out


def allocator(table):
    return sum(v for f, v in table.items() if re.match(r"_?mi_", f))


def show(title, table, least=5.0, total=None):
    print(f"\n{title}")
    for f, v in sorted(table.items(), key=lambda x: -abs(x[1])):
        if abs(v) >= least:
            print(f"  {v:10.2f}  {f}")
    if total is not None:
        print(f"  {total:10.2f}  all")


def operations():
    print("== instructions a turn, and an operation against its base loop (perf / callgrind)")
    worst = 0.0
    for p in sorted({p for p, _ in COUNTED if not p.startswith(("tr-", "cigo"))}):
        if p in NO_BASE:
            print(f"  {p:13} {turn(p):9.2f} {cg_turn(p):9.2f}")
            continue
        b = BASE.get(p, "base")
        op, cg = turn(p) - turn(b), cg_turn(p) - cg_turn(b)
        worst = max(worst, abs(op - cg))
        print(f"  {p:13} {turn(p):9.2f} {cg_turn(p):9.2f}   less {b:13} {op:9.2f} {cg:9.2f}")
    spread = max(max(v) - min(v) for (p, _), v in COUNTED.items() if not p.startswith(("tr-", "cigo")))
    print(f"  the two instruments differ by at most {worst:.2f} an operation;"
          f" eleven runs of one row differ by at most {spread:,} instructions")
    print(f"  an argument more: {turn('c2') - turn('c1'):.0f} (f1 to f2), {(turn('c4') - turn('c2')) / 2:.0f} (f2 to f4)")
    print(f"  a callee with a cell: {turn('cellcallee') - turn('base'):.0f}; the same callee plain:"
          f" {turn('plaincallee') - turn('base'):.0f}")
    print(f"  a loop with one assignment: {turn('plain-mov'):.0f} plain, {turn('cell-mov'):.0f} with a cell;"
          f" with no statement {turn('plain-empty'):.0f} and {turn('cell-empty'):.0f}")
    for op in ("add", "field", "mov"):
        print(f"  a statement more ({op}): {turn('plain-' + op) - turn('plain-empty'):.0f} plain,"
              f" {turn('cell-' + op) - turn('cell-empty'):.0f} with a cell")


# The parts of a call. A row of call-lines.tsv is tried against these in
# order: the function its machine code lies in, the cig function it was
# compiled from, and that function's file and line.
def line(place, path="src/vm/mod.rs"):
    m = re.fullmatch(re.escape(path) + r":(\d+)", place)
    return int(m.group(1)) if m else None


def part(outer, fn, place):
    fn = re.sub(r"<.*>$", "", fn)  # one function, whatever it was made for
    n = line(place)
    call, ret = fn.startswith("quick_call"), fn.startswith("quick_ret")
    if (fn in ("fast", "clone", "Machine::run_fast") and place in ("src/vm/mod.rs:6067", "src/value.rs:28", "src/value.rs:?")) \
            or "drop_glue" in outer + fn or fn == "clone":
        return "the callee found: getup, the function counted up, the old one dropped"
    if (call and n and 5236 <= n <= 5254) or fn in ("get", "compiled", "compiled_parts", "entry", "ptr_eq"):
        return "the callee checked"
    if (call and (place.startswith("src/interp/eval.rs") or (n and 5255 <= n <= 5257))) \
            or fn in ("try_enter_call", "leave_calls") or (ret and (n == 5334 or place.startswith("src/interp/eval.rs"))):
        return "the depth counted, in and out"
    if (call and n and 5259 <= n <= 5261) or (ret and n and 5336 <= n <= 5338):
        return "registers cleared or filled"
    if (call and n and 5262 <= n <= 5276) or fn == "new":
        return "the frame pushed, and its upvalue list"
    if ret and n and (5290 <= n <= 5312 or 5322 <= n <= 5333):
        return "the frame read and popped"
    if ret and n and (5313 <= n <= 5321 or n in (5335, 5340, 5341)):
        return "the result moved to the caller"
    if (n and 6037 <= n <= 6044) or fn == "nest_frame":
        return "steps and loop nesting"
    if fn in ("Machine::run_fast", "Machine::run_fast_frames", "fast_run", "paired_lines") \
            or ((call or ret) and place == "src/vm/mod.rs:?"):
        return "the fast loop left and entered again, twice"
    if fn in ("fast_at", "fast", "fast_rest", "a", "b", "c", "bx", "sbx", "reg", "reg_mut", "overwrite", "width", "pair", "past_nops"):
        return "fetch and dispatch of the added bytecode, and the moves"
    return "not placed"


def split():
    calls = ("c0", "c1", "c2", "c4", "cv", "cl", "cup", "fib")
    got = {c: defaultdict(float) for c in calls}
    for r in rows("call-lines.tsv"):
        p = "not placed" if r["in"] == "(all)" else part(r["in"], r["function"], r["place"])
        got[r["call"]][p] += float(r["ins"])
    parts = []
    for c in calls:
        for p in got[c]:
            if p not in parts:
                parts.append(p)
    parts.sort(key=lambda p: (p == "not placed", -got["c1"].get(p, 0)))
    print("\n== the split of a call: instructions a call")
    print("  " + " ".join(f"{c:>7}" for c in calls) + "   fib%")
    for p in parts:
        cells = " ".join(f"{got[c].get(p, 0):7.1f}" for c in calls)
        print(f"  {cells}  {100 * got['fib'].get(p, 0) / sum(got['fib'].values()):5.1f}  {p}")
    print("  " + " ".join(f"{sum(got[c].values()):7.1f}" for c in calls) + "         all")
    proper = sum(v for p, v in got["c1"].items() if p in (
        "the callee checked", "the depth counted, in and out", "registers cleared or filled",
        "the frame pushed, and its upvalue list", "the frame read and popped", "the result moved to the caller"))
    print(f"  the call proper of f1(i) (checks, depth, registers, frame, result): {proper:.0f}")


def fib():
    least = {(r["program"], r["mode"], int(r["n"])): int(r["ins_u_least"]) for r in rows("fib.tsv")}
    print("\n== fib: instructions a call with its body")
    for a, b in ((25, 26), (26, 27)):
        # fib(n) makes 2 * fib(n + 1) - 1 calls
        calls = {25: 242_785, 26: 392_835, 27: 635_621}
        vm = (least[("fibn", "vm", b)] - least[("fibn", "vm", a)]) / (calls[b] - calls[a])
        typed = (least[(f"fib{b}", "warm", b)] - least[(f"fib{a}", "warm", a)]) / (calls[b] - calls[a])
        print(f"  {a} to {b}: on the bytecode {vm:.2f}, as a typed entry {typed:.2f}")
    print(f"  the whole of bench/compute/fib.cig over its {FIB_CALLS:,} calls:"
          f" {CG_ALL[('fib', 'whole')] / FIB_CALLS:.1f} ({CG_ALL[('fib', 'whole')]:,} instructions)")


def blocks():
    got = defaultdict(lambda: defaultdict(int))
    for r in rows("blocks.tsv"):
        got[(r["program"], r["n"])][(r["what"], r["bytes"])] += int(r["count"])
    print("\n== blocks asked of the allocator a turn (or a node), by size in bytes")
    for p in sorted({p for p, n in got if n != "whole"}):
        lo, hi = sorted((n for q, n in got if q == p), key=int)
        per = (int(hi) - int(lo)) if not p.startswith("tr-") else 2 ** (int(hi) + 1) - 2 ** (int(lo) + 1)
        made = {b: (got[(p, hi)][(w, b)] - got[(p, lo)].get((w, b), 0)) / per
                for (w, b) in got[(p, hi)] if w == "block" and b.isdigit()}
        made = {int(b): v for b, v in made.items() if abs(v) > 1e-4}
        freed = (got[(p, hi)][("free", "")] - got[(p, lo)][("free", "")]) / per
        sizes_ = ", ".join(f"{v:.3f} of {b}" for b, v in sorted(made.items()))
        print(f"  {p:10} {sum(made.values()):6.3f} blocks, {sum(b * v for b, v in made.items()):7.2f} bytes"
              f" ({sizes_}); {freed:.3f} frees")
    for p in sorted({p for p, n in got if n == "whole"}):
        g = got[(p, "whole")]
        made = {int(b): c for (w, b), c in g.items() if w == "block"}
        top = ", ".join(f"{c:,} of {b}" for b, c in sorted(made.items(), key=lambda x: -x[1])[:3])
        print(f"  {p} whole: {sum(made.values()):,} blocks, {sum(b * c for b, c in made.items()):,} bytes,"
              f" {g[('free', '')]:,} frees; most asked for: {top}")


def closures():
    print("\n== a closure")
    for p, b in (("mk0", "base"), ("mk1", "mkbase1"), ("mk3", "mkbase3"), ("mkcell1", "base"), ("mkcell3", "base")):
        print(f"  {p:8} {turn(p) - turn(b):8.1f} instructions a turn over {b}")
    print(f"  a capture more, with its cell made already: {(turn('mk3') - turn('mkbase3') - turn('mk1') + turn('mkbase1')) / 2:.1f}")
    print(f"  the same loop with a cell and no closure, over the plain loop: {turn('cellbase') - turn('base'):.0f}")
    print(f"  read inside the closure {turn('in-read') - turn('in-base'):+.0f}, write {turn('in-write') - turn('in-base'):+.0f};"
          f" read by the owner {turn('own-read') - turn('mkbase1'):+.0f}, write {turn('own-write') - turn('mkbase1'):+.0f}")
    print(f"  a closure with one upvalue called, over one with none: {turn('cup') - turn('cl'):.0f}")
    mk0 = by_function("mk0", "base")
    away = sum(mk0[f] for f in ("Machine::run_frame_code", "Machine::run_fast", "Machine::run_fast_frames"))
    drops = sum(v for f, v in mk0.items() if "drop" in f)
    print(f"  mk0: leaving the fast loop and coming back {away:.0f}, the allocator {allocator(mk0):.0f}, drops {drops:.0f}")
    show("mk0 less base, by function", mk0, total=cg_op("mk0", "base"))
    for p, b in (("mk1", "mkbase1"), ("mkcell1", "base"), ("in-write", "in-base"), ("own-write", "mkbase1"),
                 ("cell-empty", "plain-empty"), ("cell-mov", "plain-mov")):
        show(f"{p} less {b}, by function", by_function(p, b), total=cg_op(p, b))
    turns = 100_000
    whole = {f: v[0] / turns for f, v in CG_FN[("closures", "whole")].items()}
    show(f"bench/compute/closures.cig, a turn of {turns:,} (the start included)", whole, least=35,
         total=CG_ALL[("closures", "whole")] / turns)
    alloc = allocator(whole)
    drops = sum(v for f, v in whole.items() if "drop" in f)
    general = sum(whole.get(f, 0) for f in ("Machine::set_abs", "Machine::get_abs", "Machine::write_result", "Machine::release"))
    print(f"  the allocator {alloc:.0f}, drops {drops:.0f}, the general path's register traffic {general:.0f};"
          f" run_frame_code {100 * whole['Machine::run_frame_code'] * turns / CG_ALL[('closures', 'whole')]:.0f}%")


def cigo():
    fns = list(rows("cigo-functions.tsv"))
    n = lambda col: sum(int(r[col]) for r in fns)
    has = lambda col: sum(1 for r in fns if int(r[col]))
    entered = [r for r in fns if int(r["entered"])]
    print("\n== cigo's start (orchestrate.cig -- --version)")
    print(f"  {len(fns):,} functions; {has('upvalues')} have an upvalue; {has('cellnew_instructions')} have a cellnew")
    print(f"  {n('closure_instructions'):,} closure instructions, {fns[0]['closure_instructions']} of them in the top level;"
          f" {n('cellnew_instructions'):,} cellnew, {fns[0]['cellnew_instructions']} in the top level")
    print(f"  {len(entered)} functions entered: the top level and {len(entered) - 1} of its"
          f" {fns[0]['children']} children ({100 * (len(entered) - 1) / int(fns[0]['children']):.1f}%);"
          f" {sum(1 for r in entered if int(r['cellnew_instructions']))} of them have a cellnew")
    ran = {r["instruction"]: int(r["times_run"]) for r in rows("cigo-run.tsv")}
    print(f"  the run made {ran['closure']} closures and {ran['cellnew']} cells;"
          f" {min(COUNTED[('cigo-version', 0)]):,} instructions (the least of five)")


def node():
    print("\n== a node of trees: instructions a node")
    nodes = lambda d: 2 ** (d + 1) - 1
    per = {}
    for a, b in ((14, 15), (15, 16)):
        d = {p: (min(COUNTED[(p, b)]) - min(COUNTED[(p, a)])) / (nodes(b) - nodes(a)) for p in ("tr-make", "tr-check", "tr-drop")}
        per[(a, b)] = (d["tr-make"], d["tr-check"] - d["tr-make"], d["tr-drop"] - d["tr-make"])
        print(f"  depth {a} to {b}: build {per[(a, b)][0]:.1f}, check {per[(a, b)][1]:.1f}, drop {per[(a, b)][2]:.1f},"
              f" all three {sum(per[(a, b)]):.0f}")
    n = nodes(15) - nodes(14)
    build = by_function("tr-make", per=n)
    check = by_function("tr-check", "tr-make", per=n)
    drop = by_function("tr-drop", "tr-make", per=n)
    show("build, by function", build, total=cg_op("tr-make", per=n))
    show("check, by function", check, total=cg_op("tr-check", "tr-make", per=n))
    show("drop, by function", drop, total=cg_op("tr-drop", "tr-make", per=n))
    for name, t in (("build", by_function("tr-make", per=n, what=1)), ("check", by_function("tr-check", "tr-make", per=n, what=1)),
                    ("drop", by_function("tr-drop", "tr-make", per=n, what=1))):
        show(f"{name}: times called a node", t, least=0.4)
    whole = sum(per[(14, 15)])  # perf's node, as above
    hot = build["_mi_theap_malloc_zero"] + build["mi_malloc"] + drop["mi_free"]
    alloc = allocator(build) + allocator(check) + allocator(drop)
    dropping = cg_op("tr-drop", "tr-make", per=n)
    frames = build["Machine::run_fast_frames"] + check["Machine::run_fast_frames"]
    print(f"\n  a node: {whole:.0f}")
    print(f"  the allocator: its three entries (_mi_theap_malloc_zero, mi_malloc, mi_free) {hot:.0f} ({100 * hot / whole:.1f}%);"
          f" every function of it, new pages included, {alloc:.0f} ({100 * alloc / whole:.1f}%)")
    for name, a in (("the three entries", build["_mi_theap_malloc_zero"] + build["mi_malloc"]), ("every function", allocator(build))):
        print(f"  making and freeing, the build's allocator by {name} and the whole drop:"
              f" {a + dropping:.0f} ({100 * (a + dropping) / whole:.1f}%)")
    print(f"  run_fast_frames for the two calls: {frames:.0f}")
    fib_call = CG_ALL[("fib", "whole")] / FIB_CALLS
    print(f"  two calls at fib's {fib_call:.0f}: {2 * fib_call:.0f} ({100 * 2 * fib_call / whole:.0f}% of a node)")
    t = CG_ALL[("trees", "whole")]
    lists = nodes(13) + nodes(12) + sum(c * nodes(d) for c, d in ((4096, 4), (1024, 6), (256, 8), (64, 10), (16, 12)))
    print(f"  bench/compute/trees.cig: {t:,} instructions; {lists:,} lists by its text; {t / lists:.0f} a list")
    tw = {f: v[0] for f, v in CG_FN[("trees", "whole")].items()}
    print(f"  the allocator's share of that run: {100 * allocator(tw) / t:.1f}%; drops {100 * sum(v for f, v in tw.items() if 'drop' in f) / t:.1f}%;"
          f" run_fast_frames {100 * tw['Machine::run_fast_frames'] / t:.1f}%; run_fast {100 * tw['Machine::run_fast'] / t:.1f}%")


def copies():
    got = defaultdict(list)
    for r in rows("copies.tsv"):
        got[r["program"]].append(r)
    print("\n== copies of a value (clone, store into a register, move) and drops called out of line")
    for p, rs in got.items():
        total = next(int(r["instructions"]) for r in rs if r["kind"] == "(all)")
        bc = next(int(r["values"]) for r in rs if r["kind"].startswith("(bytecode"))
        places = [r for r in rs if not r["kind"].startswith("(")]
        ins = {k: sum(int(r["instructions"]) for r in places if r["kind"] == k) for k in ("clone", "store", "move", "drop")}
        vals = {k: sum(int(r["values"]) for r in places if r["kind"] == k) for k in ins}
        ten = sum(sorted((int(r["instructions"]) for r in places), reverse=True)[:10])
        copied = vals["clone"] + vals["store"] + vals["move"]
        print(f"  {p:9} {total:>13,} instructions, {bc:>10,} bytecode instructions ({total / bc:.1f} each);"
              f" {vals['clone']:,} clones, {vals['store']:,} stores, {vals['move']:,} moves: {copied / bc:.2f} a bytecode instruction;"
              f" share {' / '.join(f'{100 * ins[k] / total:.2f}' for k in ins)} = {100 * sum(ins.values()) / total:.1f}%;"
              f" ten hottest places {100 * ten / total:.1f}%")
        for r in sorted(places, key=lambda r: -int(r["instructions"]))[:5]:
            print(f"      {100 * int(r['instructions']) / total:5.2f}%  {int(r['values']):>10,} values  {r['kind']:5} {r['place']}")
    whole = {f: v[0] for f, v in CG_FN[("richards", "whole")].items()}
    print(f"  richards by function: run_fast {100 * whole['Machine::run_fast'] / CG_ALL[('richards', 'whole')]:.0f}%")


def misses():
    got = defaultdict(dict)
    places = defaultdict(lambda: defaultdict(int))
    for r in rows("misses.tsv"):
        key = (r["program"], r["counter"])
        if r["kind"] == "(all)":
            got[key]["all"] = int(r["count"])
        elif r["place"].startswith("(every"):
            got[key][r["kind"]] = float(r["count"])
        else:
            places[key][r["kind"]] += int(r["count"])
    print("\n== data-cache misses of a whole run")
    for p in dict.fromkeys(p for p, _ in got):
        ins, l1, l2 = (got[(p, c)]["all"] for c in ("instructions", "L1-dcache-load-misses", "l2_rqsts.miss"))
        out = f"  {p:9} L1 load misses {l1:>8,} ({1000 * l1 / ins:.3f} a thousand instructions), l2_rqsts.miss {l2:>8,};"
        for c in ("l1_miss samples", "l2_miss samples"):
            g = got[(p, c)]
            share = g["(copy places)"]
            listed = sum(v for k, v in places[(p, c)].items() if k != "other")
            out += (f" {c}: {g['all']:,}, at copy places {share:.1f}% (clone {g['clone']:.1f}, drop {g['drop']:.1f};"
                    f" the 25 listed places alone give {100 * listed / g['all']:.1f}%);")
        print(out)


def deep():
    print("\n== a list nested by `xs = [xs]`, dropped")
    for engine in ("vm", "tree"):
        rs = [r for r in rows("deep.tsv") if r["engine"] == engine]
        ok = max(int(r["depth"]) for r in rs if r["exit"] == "0")
        bad = [r for r in rs if r["exit"] != "0"]
        first = min(bad, key=lambda r: int(r["depth"]))
        print(f"  {engine}: the deepest that passed {ok:,}; the shallowest that failed {int(first['depth']):,}"
              f" (exit {first['exit']}, printed: {first['printed']})")


if __name__ == "__main__":
    operations()
    for program, base in (("cm-list", "base"), ("cm-str", "base"), ("cb-int", "base"), ("cb-abs", "base"),
                          ("cellcallee", "plaincallee"), ("cellcaller", "cellbase"), ("callback", "callbackbase"),
                          ("tail", "c1"), ("cup", "cl")):
        show(f"{program} less {base}, by function", by_function(program, base), total=cg_op(program, base))
    split()
    fib()
    closures()
    blocks()
    cigo()
    node()
    copies()
    misses()
    deep()
