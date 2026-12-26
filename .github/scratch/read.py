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
for side in ("sp7", "port-sp7"):
    for name in ("sources.jsonl", "audio.jsonl", "effects.jsonl", "ai.jsonl"):
        for j in recs(side, name):
            if 406 <= j.get("frame", -1) <= 409 and j.get("rec") != "ai":
                print(f"  {side} {name} {s(j)}")
# every frame before the first count difference whose caller order differs, per run
def who(j):
    return j.get("at") or f"{j.get('fn') or ''}[{j['mod']}+{j['rva']}]"
import re
for run in sorted(d[5:] for d in os.listdir(out) if d.startswith("port-") and os.path.isdir(os.path.join(out, d))):
    c, p = recs(run, "rand.jsonl"), recs("port-" + run, "rand.jsonl")
    if not c or not p:
        continue
    cf, pf = collections.defaultdict(list), collections.defaultdict(list)
    for j in c: cf[j["frame"]].append(who(j))
    for j in p: pf[j["frame"]].append(who(j))
    # learn the partner of each C++ caller from frames with equal counts, by majority
    pair = collections.defaultdict(collections.Counter)
    first_count = None
    for f in sorted(set(cf) | set(pf)):
        if len(cf[f]) != len(pf[f]):
            first_count = f; break
        for a, b in zip(cf[f], pf[f]):
            pair[a][b] += 1
    odd = []
    for f in sorted(cf):
        if first_count is not None and f >= first_count: break
        for k, (a, b) in enumerate(zip(cf[f], pf[f])):
            best = pair[a].most_common(1)[0]
            if pair[a][b] * 20 < best[1] and pair[a][b] < 3:
                odd.append((f, k, a, b)); break
    print(f"== {run}: first count difference {first_count}; frames before it with an unusual pairing: {len(odd)}")
    for f, k, a, b in odd[:6]:
        print(f"   f{f} draw {k}: C++ {a} | port {b}")
