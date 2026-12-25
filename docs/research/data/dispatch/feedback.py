"""feedback.py: what each site of each compute program saw (`cig __feedback`, a recording of the whole run), set
against how often the site was dispatched (sites.tsv, from analyze.py).

A site that looks at a type or a shape is one of: operands (arithmetic, a comparison, an index, `neg`), field (a field read or
written), call (a function value called, or a function called by its index), method. It "saw one" when each operand's set
has one member, the field one shape and no mark, the call one callee and no mark, the method one receiver type.

Writes raw/feedback-NAME.txt (the records as printed), specialize-sites.tsv (program, function, pc, instruction, kind,
what it saw, one or not, dispatches) and specialize.tsv (program, dispatches, at sites that look at a type or shape,
of those at sites that saw one; then the same split by kind).
"""
import collections, os, re, sys
from common import *

KINDS = ["operands", "field", "call", "method"]


def records(name):
    r = run([CIG, "__feedback", PROGRAMS[name]], BYTECODE)
    text = r.stdout + r.stderr
    open(os.path.join(HERE, f"raw/feedback-{name}.txt"), "w").write(text)
    out, fn = {}, None
    for line in text.splitlines():
        m = re.match(r"fn(\d+) ", line)
        if m:
            fn = int(m[1])
            continue
        m = re.match(r"  (\d+) (\S+) (operands|field|call|method) (.*)$", line)
        if m and fn is not None:
            kind, rest = m[3], m[4]
            if kind == "operands":
                sets = re.findall(r"\{([^}]*)\}", rest)
                sizes = [len([x for x in s.split(",") if x.strip()]) for s in sets]
                # an instruction of one operand (`neg`) leaves the other set empty
                one = len(sets) == 2 and max(sizes) == 1
            elif kind == "field":
                one = len(re.findall(r"\{[^}]*\}", rest)) == 1 and "more" not in rest.split("}")[-1]
            elif kind == "call":
                one = len(re.findall(r"fn\d+", rest)) == 1 and "more" not in rest
            else:
                sets = re.findall(r"\{([^}]*)\}", rest)
                one = len(sets) == 1 and len([x for x in sets[0].split(",") if x.strip()]) == 1
            out[(fn, int(m[1]))] = (m[2].replace(".", "_"), kind, rest, one)
    return out


if __name__ == "__main__":
    sites = collections.defaultdict(list)
    for line in list(open(os.path.join(HERE, "sites.tsv")))[1:]:
        p, f, pc, op, n = line.rstrip("\n").split("\t")
        sites[p].append((int(f), int(pc), op, int(n)))
    S = open(os.path.join(HERE, "specialize-sites.tsv"), "w")
    S.write("program\tfunction\tpc\tinstruction\tkind\tsaw\tone\tdispatches\n")
    T = open(os.path.join(HERE, "specialize.tsv"), "w")
    T.write("program\tdispatches\tlooking\tlooking_saw_one\t" + "\t".join(f"{k}\t{k}_saw_one" for k in KINDS) + "\tsites_looking\tsites_saw_one\tunseen_dispatches\n")
    for name in sys.argv[1:] or [n for n in NAMES if n in sites]:
        rec = records(name)
        total = sum(n for *_, n in sites[name])
        by, one_by, ns, ns1, unseen = collections.Counter(), collections.Counter(), 0, 0, 0
        for f, pc, op, n in sites[name]:
            r = rec.get((f, pc))
            if r is None:
                continue
            mnem, kind, saw, one = r
            if mnem != op and not (op == "steps+steps"):
                unseen += n      # the record and the listing disagree on the instruction: counted apart, never silently
                continue
            by[kind] += n
            ns += 1
            if one:
                one_by[kind] += n
                ns1 += 1
            S.write(f"{name}\t{f}\t{pc}\t{op}\t{kind}\t{saw}\t{int(one)}\t{n}\n")
        look, look1 = sum(by.values()), sum(one_by.values())
        T.write(f"{name}\t{total}\t{look}\t{look1}\t" + "\t".join(f"{by[k]}\t{one_by[k]}" for k in KINDS) + f"\t{ns}\t{ns1}\t{unseen}\n")
        print(f"{name:10} dispatches {total:>9,} looking {look / total:6.1%} of which one {look1 / max(look, 1):7.2%}  sites {ns1}/{ns}  mismatch {unseen}", flush=True)
