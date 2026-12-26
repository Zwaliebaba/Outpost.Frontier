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
def frames(run, lo, hi, names=("rand.jsonl", "iclient.jsonl")):
    for side in (run, "port-" + run):
        for name in names:
            for j in recs(side, name):
                if lo <= j.get("frame", -1) <= hi:
                    if name == "rand.jsonl":
                        print(f"  {side} f{j['frame']} #{j['i']} {who(j)}")
                    else:
                        print(f"  {side} f{j['frame']} {s(j)}")
print("=== sp7 f406-409"); frames("sp7", 406, 409)
print("=== la1 f3939-3940"); frames("la1", 3939, 3940)
print("=== o1 f12799-12800"); frames("o1", 12799, 12800)
print("=== o1b f328-329"); frames("o1b", 328, 329)
print("=== sp13 f1261-1262"); frames("sp13", 1261, 1262)
print("=== o1d f4619-4620"); frames("o1d", 4619, 4620)
print("=== e1 interchange")
for a, b in (("x-e1", "y-e1"),):
    c, p = recs(a, "rand.jsonl"), recs(b, "rand.jsonl")
    print(f"  rand {len(c)} / {len(p)}")
    cf = collections.Counter(j["frame"] for j in c); pf = collections.Counter(j["frame"] for j in p)
    d = sorted(f for f in set(cf) | set(pf) if cf[f] != pf[f])
    print("  frames with other counts:", [(f, cf[f], pf[f]) for f in d[:20]])
    for f in d[:2]:
        for side, r in ((a, c), (b, p)):
            for j in r:
                if j["frame"] == f:
                    print(f"  {side} f{f} #{j['i']} {who(j)}")
    c, p = recs(a, "iclient.jsonl"), recs(b, "iclient.jsonl")
    print(f"  iclient {len(c)} / {len(p)}")
    n = 0
    for i in range(min(len(c), len(p))):
        if c[i] != p[i]:
            print("  C++ ", s(c[i], 700)); print("  port", s(p[i], 700)); n += 1
            if n >= 6: break
    for side in (a, b):
        r = recs(side, "iclient.jsonl")
        for j in r:
            if 215 <= j["frame"] <= 226:
                print(f"  {side} f{j['frame']} {s(j, 500)}")
        t = recs(side, "ai.jsonl")
        print("  ai kinds", side, dict(collections.Counter(j.get("rec") for j in t)))
        for j in t:
            if j.get("rec") in ("contact", "solid") and j["frame"] <= 260:
                print(f"  {side} {s(j, 500)}")
        ss = recs(side, "session.jsonl")
        for j in ss:
            if j.get("rec") in ("script", "start", "quit"):
                print(f"  {side} {s(j, 260)}")
