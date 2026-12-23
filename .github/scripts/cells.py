import sys,struct
from pathlib import Path
cpp,port=Path(sys.argv[1]),Path(sys.argv[2])
def shot(root,run,label):
    return sorted(p for p in root.rglob(f"shot_*_{label}.bmp") if p.parent.name==run)[0]
def bmp(p):
    b=p.read_bytes(); off=struct.unpack("<I",b[10:14])[0]; w,h=struct.unpack("<ii",b[18:26]); bpp=struct.unpack("<H",b[28:30])[0]//8
    st=(w*bpp+3)//4*4; H=abs(h)
    def px(x,y):
        r=(H-1-y) if h>0 else y; o=off+r*st+x*bpp
        return b[o+2],b[o+1],b[o]
    return w,H,px
W={1590:[(560,370,650,460)],1620:[(570,380,715,520),(380,310,520,390)],1650:[(570,380,715,520),(440,310,520,390),(0,250,200,440)],1680:[(570,380,715,520),(440,310,520,390)],1740:[(570,370,650,520)],1890:[(560,300,720,460)],1920:[(560,240,860,460)]}
for n,boxes in W.items():
    lab=f"explosion-{n}"; a,b=bmp(shot(cpp,"bp1",lab)),bmp(shot(port,"port-bp1",lab))
    off=[[max(abs(p-q) for p,q in zip(a[2](x,y),b[2](x,y))) for x in range(a[0])] for y in range(a[1])]
    print("====",lab,a[:2],b[:2])
    for x0,y0,x1,y1 in boxes:
        print("-- box",x0,y0,x1,y1,": count of pixels off by more than 8 in 8x8 cells")
        print("        "+" ".join(f"{x:3d}" for x in range(x0,x1,8)))
        best=[]
        for y in range(y0,y1,8):
            row=[]
            for x in range(x0,x1,8):
                c=sum(1 for j in range(y,min(y+8,a[1])) for i in range(x,min(x+8,a[0])) if off[j][i]>8)
                row.append(c); best.append((c,x,y))
            print(f"   {y:4d} "+" ".join(f"{c:3d}" if c else "  ." for c in row))
        best.sort(reverse=True)
        for c,x,y in best[:6]:
            m=lambda im:tuple(round(sum(im[2](i,j)[k] for j in range(y,y+8) for i in range(x,x+8))/64) for k in range(3))
            print(f"   cell {x},{y} off {c}: C++ {m(a)} port {m(b)}")
