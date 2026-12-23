"""Scratch: the first frame in which a random number goes to another caller (D1421, D852)."""
import json, sys
from collections import Counter, defaultdict
from pathlib import Path
cpp, port = Path(sys.argv[1]), Path(sys.argv[2])
def find(root, run):
    h = [p for p in root.rglob("rand.jsonl") if p.parent.name == run]
    return h[0] if h else None
def rd(p):
    o = defaultdict(list)
    for l in open(p, encoding="utf-8", errors="replace"):
        if '"rec":"rand"' not in l: continue
        r = json.loads(l)
        o[r["frame"]].append(r["at"].replace("\\", "/").split("crates/")[-1] if "at" in r else f'{r["fn"] or "?"} [{r["mod"]}+{r["rva"]}]')
    return o
runs, meet = {}, defaultdict(Counter)
for line in open(sys.argv[3], encoding="utf-8"):
    w = line.split()
    if not w or w[0].startswith("#"): continue
    a, b = find(port, w[0]), find(cpp, w[2])
    if not a or not b: continue
    p, c = rd(a), rd(b)
    last = min(max(p, default=0), max(c, default=0))
    runs[w[0]] = (p, c, last)
    for f in range(last + 1):
        if len(p[f]) == len(c[f]):
            for x, y in zip(c[f], p[f]): meet[x][y] += 1
def odd(x, y):
    n = meet[x]; return n[y] < 0.10 * n.most_common(1)[0][1]
short = lambda s: s.replace("game-app/src/", "app/").replace("game-sim/src/", "sim/").replace("game-logic/src/", "logic/").replace("`anonymous namespace'::", "")
print("==== ORDER")
for name, (p, c, last) in runs.items():
    first = next((f for f in range(last + 1) if len(p[f]) == len(c[f]) and any(odd(x, y) for x, y in zip(c[f], p[f]))), None)
    count = next((f for f in range(last + 1) if len(p[f]) != len(c[f])), None)
    n = sum(1 for f in range(last + 1) if len(p[f]) == len(c[f]) and any(odd(x, y) for x, y in zip(c[f], p[f])))
    print(f"{name:12} first other order {first}, first other count {count}, last {last}, frames with other order {n}")
    if first is not None:
        k = 0
        for i, (x, y) in enumerate(zip(c[first], p[first])):
            if odd(x, y) and k < 9:
                k += 1; print(f"      {i}: C++ {short(x)} | port {short(y)}")
print("==== SITES (C++ site: port sites)")
for x, n in sorted(meet.items()):
    if len(n) > 1: print(short(x), "::", "; ".join(f"{short(y)} {k}" for y, k in n.most_common(4)))
