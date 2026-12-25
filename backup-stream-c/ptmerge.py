import re,sys
prefer=sys.argv[1]; only=set(map(int,sys.argv[2].split(','))) if len(sys.argv)>2 else None
p='design/playtest-bugs.md'; s=open(p).read()
def f(m):
    rows={}
    for side in (1,2):
        for l in m.group(side).splitlines(True):
            n=int(re.match(r"\| PT(\d+) ",l).group(1))
            if side==2 and only is not None and n not in only: continue
            if n in rows and rows[n]!=l: print('DIFF',n)
            if n not in rows or prefer=='theirs': rows[n]=l
    return ''.join(rows[k] for k in sorted(rows))
s=re.sub(r"<<<<<<< [^\n]*\n(.*?)=======\n(.*?)>>>>>>> [^\n]*\n",f,s,flags=re.S)
open(p,'w').write(s)
ids=[int(x) for x in re.findall(r"^\| PT(\d+) ",s,re.M)]; print(ids[-12:],ids==sorted(set(ids)))
