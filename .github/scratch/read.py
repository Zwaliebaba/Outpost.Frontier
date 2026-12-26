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

for side in ("x-e1", "y-e1"):
    src = [(j["frame"], j.get("rec"), j.get("arch"), j.get("loop")) for j in recs(side, "sources.jsonl")]
    print(f"== {side} sources: {len(src)}")
    for x in src[:200]: print("   ", x)
    c = collections.Counter(j.get("frame") for j in recs(side, "rand.jsonl"))
    print("   draws:", sorted(c.items()))
    for name in ("iclient.jsonl", "audio.jsonl"):
        for j in recs(side, name):
            if 150 <= j.get("frame", -1) <= 260 and j.get("m") not in ("SendServerObjectUpdate",):
                print(f"   {name} {s(j, 200)}")
