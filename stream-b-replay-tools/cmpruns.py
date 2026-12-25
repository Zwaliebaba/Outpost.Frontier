import sys,json,os
S=os.environ['S']
import re
def strip(l): return re.sub(r'(\.rs:)\d+',r'\1',l)
def first(a,b):
    A=open(a,errors='replace'); B=open(b,errors='replace')
    n=0
    while True:
        x=A.readline(); y=B.readline(); n+=1
        if x!=y and strip(x)!=strip(y):
            f=lambda l: json.loads(l).get('frame') if l.strip().startswith('{') else None
            try: return (f(x),f(y),n)
            except Exception: return ('?',n)
        if not x: return None
for n in sys.argv[3:]:
    out=[]
    for k in ('rand','ai','effects','iclient','mission'):
        a=f'{S}/z/{sys.argv[1].replace("@",n)}/{k}.jsonl'; b=f'{S}/z/{sys.argv[2].replace("@",n)}/{k}.jsonl'
        if os.path.exists(a) and os.path.exists(b): out.append(f'{k}:{first(a,b)}')
    print(n,' '.join(out))
