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
def s(j, cut=700):
    return json.dumps(j, separators=(",", ":"))[:cut]
RUNS = "o1d o1b af1 sn1 sn2 sp7 la1 o1 sp13 neb4 neb1 jg1 dr1 sp3 sp5 o1c".split()
for run in RUNS:
    print(f"==== {run}")
    c, p = recs(run, "ai.jsonl"), recs("port-" + run, "ai.jsonl")
    kinds = collections.Counter(j.get("rec") for j in c)
    print("  ai kinds C++", dict(kinds), "port", dict(collections.Counter(j.get("rec") for j in p)))
    pm = {(j["frame"], j.get("rec"), j.get("id")): j for j in p}
    shown = 0
    seen_ids = set()
    perframe = collections.Counter()
    for j in c:
        k = (j["frame"], j.get("rec"), j.get("id"))
        q = pm.get(k)
        if q is None:
            if shown < 3:
                print("  ai: port lacks", s(j, 300)); shown += 1
            continue
        if q != j:
            perframe[j["frame"]] += 1
            if j.get("id") not in seen_ids and len(seen_ids) < 4:
                seen_ids.add(j.get("id"))
                d = [f for f in j if j[f] != q.get(f)]
                print(f"  ai first diff of id {j.get('id')} at f{j['frame']}: fields {d}")
                print("    C++ ", s(j)); print("    port", s(q))
    fr = sorted(perframe)[:12]
    print("  ai diff frames:", [(f, perframe[f]) for f in fr], "total frames", len(perframe))
    # rand
    c, p = recs(run, "rand.jsonl"), recs("port-" + run, "rand.jsonl")
    n = min(len(c), len(p))
    fv = next((i for i in range(n) if c[i]["v"] != p[i]["v"]), None)
    ff = next((i for i in range(n) if c[i]["frame"] != p[i]["frame"]), None)
    print(f"  rand: {len(c)} / {len(p)} draws; first other value at index {fv}; first other frame at index {ff}")
    for at in sorted({x for x in (fv, ff) if x is not None}):
        for i in range(max(0, at - 4), min(n, at + 8)):
            cc, pp = c[i], p[i]
            print(f"    {i}: C++ f{cc['frame']} v{cc['v']} {cc.get('fn') or ''}[{cc['mod']}+{cc['rva']}] | port f{pp['frame']} v{pp['v']} {pp['at']}")
    # iclient
    c, p = recs(run, "iclient.jsonl"), recs("port-" + run, "iclient.jsonl")
    shown = 0
    for i in range(min(len(c), len(p))):
        if c[i] != p[i]:
            print("  iclient C++ ", s(c[i], 500)); print("  iclient port", s(p[i], 500))
            shown += 1
            if shown >= 3: break
    print(f"  iclient: {len(c)} / {len(p)} records")
