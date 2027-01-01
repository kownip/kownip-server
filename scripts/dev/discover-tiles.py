#!/usr/bin/env python3
"""Makes the tile patterns of the Discover page (kow/apps/app/src/discover/patterns.ts). Takes about 20 seconds.

Random staggered tilings of a rectangle: no joint crosses all of it, no four corners meet, and the joints are short.
Run: python3 scripts/dev/discover-tiles.py kow/apps/app/src/discover/patterns.ts
"""
import random,time,json,sys
from multiprocessing import Pool
SH=[(4,6),(3,5),(3,4),(2,3),(5,3),(6,4),(7,4),(3,2),(4,3),(5,4),(7,5)]
def stats(g,W,H):
    v=h=0
    for x in range(1,W):
        r=0
        for y in range(H):
            r=r+1 if g[y][x-1]!=g[y][x] else 0; v=max(v,r)
    for y in range(1,H):
        r=0
        for x in range(W):
            r=r+1 if g[y-1][x]!=g[y][x] else 0; h=max(h,r)
    return v,h
def gen(a):
    W,H,lo,hi,big,seed,secs=a; R=random.Random(seed); best={}; end=time.time()+secs
    shapes=[s for s in SH if s[0]<=W-2]
    while time.time()<end:
        g=[[-1]*W for _ in range(H)]; T=[]; ops=[0]
        def fill():
            ops[0]+=1
            if ops[0]>600: return False
            spot=next(((x,y) for x in range(W) for y in range(H) if g[y][x]<0),None) if W>H else next(((x,y) for y in range(H) for x in range(W) if g[y][x]<0),None)
            if not spot: return lo<=len(T)<=hi
            if len(T)>=hi: return False
            x,y=spot; c=shapes[:]; R.shuffle(c)
            for w,h in c:
                if x+w>W or y+h>H or any(g[j][i]>=0 for j in range(y,y+h) for i in range(x,x+w)): continue
                if w*h==6 and sum(t[2]*t[3]==6 for t in T)>=4: continue
                if w*h>=24 and sum(t[2]*t[3]>=24 for t in T)>=big: continue
                n=len(T)
                for j in range(y,y+h):
                    for i in range(x,x+w): g[j][i]=n
                T.append((x,y,w,h))
                ok=True
                for cx,cy in((x,y),(x+w,y),(x,y+h),(x+w,y+h)):
                    if 0<cx<W and 0<cy<H:
                        q=[g[cy-1][cx-1],g[cy-1][cx],g[cy][cx-1],g[cy][cx]]
                        if -1 not in q and len(set(q))==4: ok=False
                if ok and fill(): return True
                T.pop()
                for j in range(y,y+h):
                    for i in range(x,x+w): g[j][i]=-1
            return False
        if fill():
            v,h=stats(g,W,H)
            if v<H and h<W: same=sum(1 for a in T for b in T if a[2:]==b[2:] and ((a[1]==b[1] and a[0]+a[2]==b[0]) or (a[0]==b[0] and a[1]+a[3]==b[1]))); best[tuple(sorted(T))]=(v/H+h/W+.08*same,v,h)
    return sorted(((s,T) for T,s in best.items()))[:3000]
if __name__=='__main__':
    # name: width, height, fewest and most titles, most big tiles
    sizes = {'desktop': (24, 10, 10, 16, 5), 'tablet': (16, 11, 9, 14, 4), 'phone': (8, 19, 11, 13, 3)}
    with Pool(6) as p:
        res = p.map(gen, [(*z, i, 20) for z in sizes.values() for i in (1, 2)], chunksize=1)
    out = ['// Made by scripts/dev/discover-tiles.py: do not edit by hand. Each tile is [x, y, width, height] in units, largest first.',
           "import type { Patterns } from './tiling'", '', 'export const PATTERNS: Patterns = {']
    for n, (k, z) in enumerate(sizes.items()):
        pool = sorted(res[2 * n] + res[2 * n + 1]); out.append(f'  {k}: {{ width: {z[0]}, height: {z[1]}, patterns: [')
        for c in range(z[2], z[3] + 1):
            pick = []
            for _, T in pool:
                if len(T) == c and all(len(set(T) & set(U)) <= 5 for U in pick): pick.append(T)
                if len(pick) == 3: break
            print(k, c, len(pick))
            for T in pick:
                out.append('    [' + ', '.join(str(list(t)).replace(' ', '') for t in sorted(T, key=lambda t: -t[2] * t[3])) + '],')
        out.append('  ] },')
    out.append('}')
    open(sys.argv[1], 'w').write('\n'.join(out) + '\n')
