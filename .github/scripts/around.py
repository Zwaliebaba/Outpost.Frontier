"""Scratch: what the two clients' logs say around a frame (D1421)."""
import re, sys
from collections import Counter, defaultdict
from pathlib import Path
F = re.compile(r'"frame":(\d+)')
cpp, port = Path(sys.argv[1]), Path(sys.argv[2])
WANT = []
def d(root, run):
    h = [p for p in root.rglob("rand.jsonl") if p.parent.name == run]
    return h[0].parent if h else None
def rd(p):
    o = defaultdict(list)
    with open(p, encoding="utf-8", errors="replace") as f:
        for l in f:
            m = F.search(l)
            if m: o[int(m.group(1))].append(l.strip())
    return o
for run, a, b in WANT:
    c, p = d(cpp, run), d(port, "port-" + run)
    print(f"==== {run} f{a}..f{b} {c} {p}")
    if not c or not p: continue
    names = sorted({x.name for x in c.glob("*.jsonl")} & {x.name for x in p.glob("*.jsonl")} - {"rand.jsonl", "layout.jsonl"})
    for n in names:
        x, y = rd(c / n), rd(p / n)
        first = next((f for f in sorted(set(x) | set(y)) if Counter(x[f]) != Counter(y[f])), None)
        print(f"-- {n}: C++ {sum(map(len,x.values()))} port {sum(map(len,y.values()))}, first other frame {first}")
        left = 60
        for f in range(a, b + 1):
            cx, py = Counter(x[f]), Counter(y[f])
            for side, ls in (("C++ ", x[f]), ("port", y[f])):
                oth = py if side == "C++ " else cx
                for l in ls:
                    if oth[l] or left <= 0: continue
                    left -= 1
                    print(f"  f{f} {side} {l[:420]}")

def every(run, names, a, b, keep):
    for n in names:
        x, y = rd(d(cpp, run) / n), rd(d(port, "port-" + run) / n)
        for f in range(a, b + 1):
            for side, ls in (("C++ ", x[f]), ("port", y[f])):
                for l in ls:
                    if keep(l): print(f"  {run} f{f} {side} {l[:500]}")

import json
def fl(h):
    import struct
    try: return struct.unpack(">f", bytes.fromhex(h))[0]
    except Exception: return h
print("==== sp5: ship 19 and 12, all ai, f195..f225")
every("sp5", ["ai.jsonl"], 200, 226, lambda l: '"id":19,' in l or '"id":12,' in l)
print("==== neb1 dynast")
def dyn(root, run):
    o = {}
    for f, ls in rd(d(root, run) / "layout.jsonl").items():
        v = [l for l in ls if '"rec":"dynast"' in l or '"rec":"dyncontact"' in l or '"rec":"dynplace"' in l]
        if v: o[f] = v
    return o
c, p = dyn(cpp, "neb1"), dyn(port, "port-neb1")
print(len(c), len(p))
n = 0
for f in sorted(set(c) | set(p)):
    a = [l for l in c.get(f, []) if '"rec":"dynast"' in l]; b = [l for l in p.get(f, []) if '"rec":"dynast"' in l]
    if a != b:
        n += 1
        if n <= 3 or f in (400, 480, 519, 520, 521):
            for x, y in zip(a, b):
                print(f, "C++ ", x[:3000]); print(f, "port", y[:3000])
    for l in p.get(f, []):
        if '"rec":"dyncontact"' in l and '"contacts":[]' not in l and f < 525 and n < 60: print(f, "port", l[:700])
