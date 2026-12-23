"""Scratch: where the two clients draw a different number of random numbers (D1421).

    draw_counts.py <cpp runs> <port runs> <port_runs.txt>
"""
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

FRAME = re.compile(r'"frame":(\d+)')
AT = re.compile(r'"at":"([^"]*)"')
FN = re.compile(r'"fn":"([^"]*)"')
MOD = re.compile(r'"mod":"([^"]*)"')
RVA = re.compile(r'"rva":"?([^",}]*)')
OFF = re.compile(r'"off":"?([^",}]*)')


def find(root, run):
    hits = [p for p in root.rglob("rand.jsonl") if p.parent.name == run]
    return hits[0] if hits else None


def caller(line):
    m = AT.search(line)
    if m:
        return m.group(1).replace("\\\\", "/").split("crates/")[-1]
    fn, mod, rva = FN.search(line), MOD.search(line), RVA.search(line)
    name = fn.group(1) if fn and fn.group(1) else "?"
    return f"{name} [{mod.group(1) if mod else '?'}+{rva.group(1) if rva else '?'}]"


def read(path):
    frames = defaultdict(list)
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            if '"rec":"rand"' not in line:
                continue
            frames[int(FRAME.search(line).group(1))].append(caller(line))
    return frames


def runs(items):
    out = []
    for c in items:
        if out and out[-1][0] == c:
            out[-1][1] += 1
        else:
            out.append([c, 1])
    return out


def show(title, items, limit=40):
    print(f"      {title}: {len(items)}")
    for c, n in Counter(items).most_common(limit):
        print(f"        {n:>6} {c}")


def order(title, items, limit=60):
    seq = runs(items)
    print(f"      {title}, in order: " + "; ".join(f"{n}x {c}" for c, n in seq[:limit]) + (" ..." if len(seq) > limit else ""))


cpp_root, port_root = Path(sys.argv[1]), Path(sys.argv[2])
table = []
for line in open(sys.argv[3], encoding="utf-8"):
    words = line.split()
    if not words or words[0].startswith("#"):
        continue
    port, cpp = words[0], words[2]
    a, b = find(port_root, port), find(cpp_root, cpp)
    if not a or not b:
        table.append((port, "no rand.jsonl: " + ("port " if not a else "") + ("C++" if not b else "")))
        continue
    p, c = read(a), read(b)
    last = min(max(p, default=0), max(c, default=0))
    both = sorted(f for f in set(p) | set(c) if f <= last)
    differ = [f for f in both if len(p.get(f, [])) != len(c.get(f, []))]
    total = lambda d, until: sum(len(v) for f, v in d.items() if f <= until)
    if not differ:
        table.append((port, f"same count in every frame to f{last}: {total(p, last)} draws"))
        continue
    f = differ[0]
    table.append((port, f"f{f}: port {len(p.get(f, []))}, C++ {len(c.get(f, []))}; {total(p, f - 1)} draws equal before; frames that differ {len(differ)} of {len(both)}; at f{last} port {total(p, last)}, C++ {total(c, last)}"))
    print(f"== {port} against {cpp}: first other count at f{f}")
    for g in differ[:3]:
        print(f"   f{g}")
        show("port", p.get(g, []))
        show("C++", c.get(g, []))
        if len(p.get(g, [])) + len(c.get(g, [])) < 400:
            order("port", p.get(g, []))
            order("C++", c.get(g, []))
    print("   next:", ", ".join(f"f{g} {len(p.get(g, []))}/{len(c.get(g, []))}" for g in differ[:25]))
print("==== TABLE (port/C++)")
for name, text in table:
    print(f"{name:14} {text}")
