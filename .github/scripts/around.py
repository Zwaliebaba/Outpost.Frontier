"""Scratch: what the two clients' logs say around a frame (D1421)."""
import re, sys
from collections import Counter, defaultdict
from pathlib import Path
F = re.compile(r'"frame":(\d+)')
cpp, port = Path(sys.argv[1]), Path(sys.argv[2])
WANT = [("sp5", 191, 199), ("o1d", 2897, 2900)]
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
print("==== sp5: ship 19 and 12, all ai")
every("sp5", ["ai.jsonl"], 191, 200, lambda l: '"id":19,' in l or '"id":12,' in l)
print("==== sp5: iclient f188..f197")
every("sp5", ["iclient.jsonl"], 191, 197, lambda l: True)
print("==== neb1 rand f519..f522")
every("neb1", ["rand.jsonl", "effects.jsonl"], 519, 522, lambda l: True)
print("==== neb1 rocks")
every("neb1", ["effects.jsonl"], 0, 641, lambda l: '"rec":"rock' in l)
