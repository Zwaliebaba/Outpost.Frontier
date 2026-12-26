import json, sys, os, collections
out = sys.argv[1]
def recs(run, name):
    p = os.path.join(out, run, name)
    if not os.path.exists(p):
        return []
    r = []
    with open(p, encoding="latin-1") as f:
        for l in f:
            try:
                r.append(json.loads(l))
            except Exception:
                pass
    return r
def s(j, cut=420):
    return json.dumps(j, separators=(",", ":"))[:cut]

def who(j):
    return j.get("at") or f"{j.get('fn') or ''}[{j['mod']}+{j['rva']}]"
def rle(seq):
    o = []
    for x in seq:
        if o and o[-1][0] == x: o[-1][1] += 1
        else: o.append([x, 1])
    return o
print("files:", sorted(os.listdir(os.path.join(out, "sp7"))))
want = [("sp7","port-sp7",[408,432]),("dr1","port-dr1",[196,285,288]),("ast1","port-ast1",[192]),
        ("neb4","port-neb4",[201,340]),("sp3","port-sp3",[210]),("jg1","port-jg1",[192]),("sp5","port-sp5",[216]),
        ("x-e1","y-e1",[222]),("y-e1","x-e1",[222])]
for a, b, frames in want:
    for side in (a, b) if not a[1] == "-" else (a,):
        if not os.path.isdir(os.path.join(out, side)):
            print("== no folder", side); continue
        rr = recs(side, "rand.jsonl")
        for f in frames:
            seq = rle([who(j) for j in rr if j.get("frame") == f])
            print(f"== {side} f{f}: {sum(n for _, n in seq)} draws")
            shown = 0
            for x, n in seq:
                if n > 40 and shown > 60: continue
                print(f"   {n:5d} x {x}"); shown += 1
                if shown > 140: print("   ..."); break
            for name in sorted(os.listdir(os.path.join(out, side))):
                if not name.endswith(".jsonl") or name in ("rand.jsonl", "ai.jsonl", "tick.jsonl"): continue
                k = 0
                for j in recs(side, name):
                    if j.get("frame") == f and j.get("rec") not in ("pfxrand", "bolt"):
                        print(f"   {name} {s(j, 260)}"); k += 1
                        if k > 25: break
