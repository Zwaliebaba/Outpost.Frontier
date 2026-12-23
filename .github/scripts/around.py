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

def brief(l):
    r = json.loads(l)
    return f'{r["i"]} v{r["v"]} ' + (r["at"].replace("\\", "/") if "at" in r else f'{r["fn"] or "?"}+{r["off"]} [{r["mod"]}+{r["rva"]}]')
c, p = rd(d(cpp, "sp5") / "rand.jsonl"), rd(d(port, "port-sp5") / "rand.jsonl")
print("==== sp5 rand f212..f219")
for f in range(212, 220):
    a, b = [brief(l) for l in c[f] if '"rec":"rand"' in l], [brief(l) for l in p[f] if '"rec":"rand"' in l]
    print(f"f{f}: C++ {len(a)} port {len(b)}")
    for i in range(max(len(a), len(b))):
        print(f"   {i}: C++ {a[i] if i < len(a) else '-'}  |  port {b[i] if i < len(b) else '-'}")
print("==== sp5 ship 19, every record f205..f220 in ai, effects, iclient, session, mission")
for n in ("ai.jsonl", "effects.jsonl", "iclient.jsonl", "session.jsonl", "mission.jsonl"):
    print("--", n); every("sp5", [n], 205, 220, lambda l: re.search(r'"(id|owner|ObjectId|ship|object)":19[,}]', l))
print("==== recs in ai.jsonl")
print(Counter(re.search(r'"rec":"([^"]*)"', l).group(1) for ls in rd(d(cpp, "sp5") / "ai.jsonl").values() for l in ls))
