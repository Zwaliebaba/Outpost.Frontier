import json,sys,re
from collections import Counter,defaultdict
from pathlib import Path
cpp,port=Path(sys.argv[1]),Path(sys.argv[2])
def d(root,run): return [p for p in root.rglob("layout.jsonl") if p.parent.name==run][0]
def block(p,label):
    L=open(p,encoding="utf-8",errors="replace").read().split("\n")
    at=next(i for i,l in enumerate(L) if '"rec":"scenedump",' in l and f'"label":"{label}",' in l)
    n=json.loads(L[at])["records"]; f=json.loads(L[at]).get("frame")
    return f,L[at+1:at+1+n],[l for l in L if f'"frame":{f},' in l]
for label in ("explosion-1620","explosion-1650","explosion-1890","explosion-1920","explosion-1800"):
    a,b=block(d(cpp,"bp1"),label),block(d(port,"port-bp1"),label)
    print("====",label,a[0],b[0])
    for name,x,y in (("block",a[1],b[1]),("frame",a[2],b[2])):
        X,Y=defaultdict(list),defaultdict(list)
        for s,o in ((x,X),(y,Y)):
            for l in s:
                m=re.search(r'"rec":"([^"]*)"',l)
                if m:o[m.group(1)].append(l)
        for r in sorted(set(X)|set(Y)):
            cx,cy=Counter(X[r]),Counter(Y[r]); only=[l for l in X[r] if not cy[l]]; onlyp=[l for l in Y[r] if not cx[l]]
            print("--",name,r,len(X[r]),len(Y[r]),"differ",len(only),len(onlyp))
            if r in("spaceobj","fxobj"):continue
            for s,o in(("C++ ",only),("port",onlyp)):
                for l in o[:14]:print("    ",s,l[:420])
