import json,sys,re,struct
from pathlib import Path
cpp,port=Path(sys.argv[1]),Path(sys.argv[2])
def d(root,run): return [p for p in root.rglob("layout.jsonl") if p.parent.name==run][0]
def dec(v):
    if isinstance(v,str) and re.fullmatch(r"[0-9a-f]{8}",v): return struct.unpack(">f",bytes.fromhex(v))[0]
    if isinstance(v,list): return [dec(x) for x in v]
    if isinstance(v,dict): return {k:dec(x) for k,x in v.items()}
    return v
T={p:open(d(r,p),encoding="utf-8",errors="replace").read().split("\n") for r,p in ((cpp,"bp1"),(port,"port-bp1"))}
def block(p,label):
    L=T[p]
    at=next(i for i,l in enumerate(L) if '"rec":"scenedump",' in l and f'"label":"{label}",' in l)
    return [dec(json.loads(l)) for l in L[at+1:at+1+json.loads(L[at])["records"]]]
def r(v):
    if isinstance(v,float): return float(f"{v:.4g}")
    if isinstance(v,list): return [r(x) for x in v]
    if isinstance(v,dict): return {k:r(x) for k,x in v.items()}
    return v
def diff(a,b,path=""):
    if isinstance(a,dict) and isinstance(b,dict):
        o=[]
        for k in sorted(set(a)|set(b)): o+=diff(a.get(k),b.get(k),path+"."+k)
        return o
    if isinstance(a,list) and isinstance(b,list) and len(a)==len(b):
        o=[]
        for i,(x,y) in enumerate(zip(a,b)): o+=diff(x,y,path+f"[{i}]")
        return o
    if isinstance(a,(int,float)) and isinstance(b,(int,float)) and not isinstance(a,bool):
        return [] if abs(a-b)<=1e-3*max(1,abs(a),abs(b)) else [f"{path} {a:.5g}/{b:.5g}"]
    return [] if a==b else [f"{path} {str(r(a))[:200]} / {str(r(b))[:200]}"]
for n in (1590,1620,1650,1680,1710,1740,1800,1890,1920,1950):
    label=f"explosion-{n}"
    a,b=block("bp1",label),block("port-bp1",label)
    print("====",label)
    for rec in ("pfxdraw","objlight"):
        x=[l for l in a if l["rec"]==rec]; y=[l for l in b if l["rec"]==rec]
        print("--",rec,len(x),len(y))
        if rec=="pfxdraw":
            if x: print("   keys",str(r(x[0]))[:400])
            k=0
            for i,(p,q) in enumerate(zip(x,y)):
                e=diff(p,q)
                if e and k<25: k+=1; print("   ",i,"; ".join(e)[:400])
            print("    differing:",sum(1 for p,q in zip(x,y) if diff(p,q)))
        else:
            for idn in (19,):
                p=[l for l in x if l["id"]==idn]; q=[l for l in y if l["id"]==idn]
                for u,v in zip(p,q):
                    e=diff(u,v); print("    id",idn,len(u["lights"]),len(v["lights"]),"; ".join(e)[:900] if e else "equal")
                    if e or n in(1890,): print("     C++ ",str(r(u))[:1400]); print("     port",str(r(v))[:1400])
            # objects by radius and light set
            from collections import Counter
            ck=lambda l:(l["id"],float(f'{l["radius"]:.4g}'),len(l["lights"]))
            cx,cy=Counter(map(ck,x)),Counter(map(ck,y))
            print("    light counts only C++",dict((k,v) for k,v in (cx-cy).items()),"only port",dict((k,v) for k,v in (cy-cx).items()))
