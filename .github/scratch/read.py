import sys, os, glob, io, base64, json
import numpy as np
from PIL import Image
out = sys.argv[1]
print("top:", sorted(os.listdir(out))[:400])
for d in ("wb1", "port-wb1", "fc1", "port-fc1"):
    p = os.path.join(out, d)
    print(d, sorted(f for f in os.listdir(p))[:200] if os.path.isdir(p) else "missing")
def emit(name, img, fmt="JPEG", **kw):
    b = io.BytesIO(); img.save(b, fmt, **kw)
    s = base64.b64encode(b.getvalue()).decode()
    print(f"IMGBEGIN {name} {fmt}")
    for i in range(0, len(s), 4000): print("IMGDATA " + s[i:i+4000])
    print(f"IMGEND {name}")
def shot(run, label):
    g = glob.glob(os.path.join(out, run, f"shot_*_{label}.bmp"))
    return Image.open(g[0]).convert("RGB") if g else None
crops = {
  "wide-ship-room": [(896, 384, 1408, 704), (1472, 64, 1600, 256)],
  "wide-offer": [(448, 256, 1152, 448)],
  "wide-ship-dealer": [(640, 128, 1280, 704)],
}
for label, boxes in crops.items():
    c, p = shot("wb1", label), shot("port-wb1", label)
    if c is None or p is None: print(label, "missing", c, p); continue
    a, b = np.asarray(c).astype(int), np.asarray(p).astype(int)
    d = np.abs(a - b).max(axis=2)
    off = d > 8
    print(label, "size", c.size, "off", int(off.sum()))
    ys, xs = np.nonzero(off)
    # 64-pixel tiles with the most pixels off
    tiles = {}
    for y, x in zip(ys // 64, xs // 64): tiles[(x, y)] = tiles.get((x, y), 0) + 1
    print(label, "tiles", sorted(tiles.items(), key=lambda t: -t[1])[:40])
    emit(label + "-cpp-half", c.resize((800, 450), Image.LANCZOS), quality=72)
    emit(label + "-port-half", p.resize((800, 450), Image.LANCZOS), quality=72)
    m = Image.fromarray((np.clip(d * 6, 0, 255)).astype("uint8"))
    emit(label + "-diff-half", m.resize((800, 450), Image.BOX), quality=72)
    for i, box in enumerate(boxes):
        emit(f"{label}-cpp-crop{i}", c.crop(box), "PNG")
        emit(f"{label}-port-crop{i}", p.crop(box), "PNG")
# The trees' records around the walk toggle, both sides.
for run in ("wb1", "port-wb1"):
    f = os.path.join(out, run, "tree.jsonl")
    if not os.path.exists(f): print(run, "no tree.jsonl"); continue
    for line in open(f, encoding="utf-8", errors="replace"):
        try: r = json.loads(line)
        except Exception: continue
        if r.get("dump") == 5 and r.get("name") in ("NavBar", "BaseWalkPanel", "BaseWalkToggle", "ManeuverFrame") or (r.get("dump") == 5 and 30 <= r.get("i", 0) <= 46):
            print("TREE", run, line.strip()[:900])
    s = os.path.join(out, run, "session.jsonl")
    for line in open(s, encoding="utf-8", errors="replace"):
        if '"display"' in line or '"camera"' in line or "x_scale" in line: print("SESSION", run, line.strip()[:600])
