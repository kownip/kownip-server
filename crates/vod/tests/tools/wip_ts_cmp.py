import subprocess,sys,difflib,concurrent.futures as cf,os
B='http://127.0.0.1:18777'; D=os.path.dirname(os.path.abspath(__file__))+'/clips/'
def h(src,m,extra=[]):
    r=subprocess.run(['ffmpeg','-v','error',*extra,'-i',src,'-map',m,'-fps_mode','passthrough','-f','framehash','-hash','md5','-'] if ':v' in m else ['ffmpeg','-v','error','-i',src,'-map',m,'-f','framehash','-hash','md5','-'],capture_output=True,text=True)
    rows=[l.split(',') for l in r.stdout.splitlines() if l and l[0]!='#']
    return [x[-1].strip() for x in rows],[int(x[2]) for x in rows],r.stderr.strip().splitlines()[:3]
def job(a):
    f,url,sm,dm=a
    s,_,e0=h(D+f,sm); d,p,e=h(B+url,dm)
    m=difflib.SequenceMatcher(None,s,d,autojunk=False); same=sum(b.size for b in m.get_matching_blocks()) if ':v' in sm else -1
    mono=all(b>a for a,b in zip(p,p[1:]))
    return f"{f:9} {url.split('/',3)[3]:22} src {len(s)} got {len(d)} same {same} pts {p[:1]}..{p[-1:]} mono {mono} err {e} srcerr {e0[:1]}"
J=[]
for f in 'a.ts cut.ts splice.ts two.ts wrap.ts dvb.ts b.m2ts dts.m2ts pgs.m2ts'.split():
    J+=[(f,f'/hls/{f}/index-v1.m3u8','0:v:0','0:v:0'),(f,f'/hlsfmp4/{f}/index-v1.m3u8','0:v:0','0:v:0')]
    J+=[(f,f'/hlsfmp4/{f}/index-a1.m3u8','0:a:0','0:a:0')]
J+=[('hevc.ts','/hlsfmp4/hevc.ts/index-v1.m3u8','0:v:0','0:v:0'),('hevc.ts','/hlsfmp4/hevc.ts/index-a1.m3u8','0:a:0','0:a:0'),('b.m2ts','/hls/b.m2ts/index-a2.m3u8','0:a:1','0:a:0'),('hevc.ts','/dash/hevc.ts/manifest.mpd','0:v:0','0:v:0'),('mpeg2.ts','/hlsfmp4/mpeg2.ts/index-a1.m3u8','0:a:0','0:a:0')]
with cf.ThreadPoolExecutor(3) as x:
    for r in x.map(job,J): print(r)
