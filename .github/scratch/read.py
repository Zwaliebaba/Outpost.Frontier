import json, sys, os, collections
out = sys.argv[1]
def recs(run, name):
    p = os.path.join(out, run, name)
    if not os.path.exists(p):
        return []
    r = []
    with open(p, encoding="latin-1") as f:
        for l in f:
            l = l.rstrip("\n")
            try:
                r.append((json.loads(l), l))
            except Exception:
                pass
    return r
def frame(j):
    return j.get("frame", j.get("f", -1))
def show(run, name, lo, hi, limit=400, cut=420):
    n = 0
    for j, l in recs(run, name):
        if lo <= frame(j) <= hi:
            print(f"  {run}/{name}: {l[:cut]}")
            n += 1
            if n >= limit:
                print("  ..."); break
print("== first lines")
for run in ("o1d", "port-o1d"):
    for name in sorted(os.listdir(os.path.join(out, run))):
        if name.endswith(".jsonl"):
            with open(os.path.join(out, run, name), encoding="latin-1") as f:
                print(f"{run}/{name}: {f.readline()[:300].rstrip()}")
print("== exits")
for port, cpp in (("port-neb3","neb3"),("port-rg2","rg2"),("port-soak","n1"),("port-o1c","o1c"),("port-ast1","ast1")):
    for run in (cpp, port):
        r = recs(run, "rand.jsonl")
        if not r:
            print(run, "no rand"); continue
        last = max(frame(j) for j, _ in r)
        print(f"-- {run}: last rand frame {last}, {len(r)} draws")
        show(run, "rand.jsonl", last - 1, last, 60)
        for name in ("session.jsonl", "iclient.jsonl", "mission.jsonl"):
            t = recs(run, name)
            for j, l in t[-12:]:
                print(f"  {run}/{name}: {l[:300]}")
print("== soak cpp?")
print([d for d in os.listdir(out) if "soak" in d])
print("== ws1 f410-416")
for run in ("ws1", "port-ws1"):
    show(run, "rand.jsonl", 410, 416, 80)
    show(run, "iclient.jsonl", 405, 416, 60)
print("== o1d f4200-4206")
for run in ("o1d", "port-o1d"):
    show(run, "rand.jsonl", 4200, 4206, 120)
    show(run, "iclient.jsonl", 4190, 4206, 80)
print("== o1d first iclient difference")
a = [l for j, l in recs("o1d", "iclient.jsonl")]
b = [l for j, l in recs("port-o1d", "iclient.jsonl")]
for i, (x, y) in enumerate(zip(a, b)):
    if x != y:
        for k in range(max(0, i - 3), min(len(a), len(b), i + 12)):
            print("  C++ ", a[k][:600]); print("  port", b[k][:600])
        break
