"""Scratch: what the two clients' logs say around a frame (D1421)."""
import re, sys
from collections import Counter, defaultdict
from pathlib import Path
F = re.compile(r'"frame":(\d+)')
cpp, port = Path(sys.argv[1]), Path(sys.argv[2])
WANT = [("sp5", 224, 236), ("sp7", 280, 290), ("sp7", 402, 409), ("neb1", 505, 523), ("o1d", 4190, 4207)]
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
