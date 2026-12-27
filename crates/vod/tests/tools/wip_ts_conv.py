import subprocess,sys,os,urllib.request,re,concurrent.futures as cf
import numpy as np
B='http://127.0.0.1:18777'; D=os.path.dirname(os.path.abspath(__file__))
W,H=64,36
def frames(args):
    r=subprocess.run(['ffmpeg','-v','error','-i',args,'-map','0:v:0','-vf',f'scale={W}:{H}','-fps_mode','passthrough','-pix_fmt','gray','-f','rawvideo','-'],capture_output=True)
    return np.frombuffer(r.stdout,np.uint8).reshape(-1,H*W).astype(np.int32)
def pts(args,sel):
    r=subprocess.run(['ffprobe','-v','error','-select_streams',sel,'-show_entries','frame=pts_time','-of','csv=p=0',args],capture_output=True,text=True)
    return [float(x.strip(',')) for x in r.stdout.split() if x.strip(',') not in('','N/A')]
def get(u):
    try: return urllib.request.urlopen(B+u,timeout=60).read()
    except urllib.error.HTTPError as e: return e.read()[:200]
def job(a):
    f,spec,segs=a; out=[]
    src=frames(f'{D}/clips/{f}'); sp=sorted(pts(f'{D}/clips/{f}','v:0'))
    for k in segs:
        b=get(f'/hls/{f}/seg-{k}-v1-a1{spec}.ts'); p=f'{D}/seg-{f}-{k}.ts'; open(p,'wb').write(b)
        if len(b)<1000: out.append(f'{f} seg{k} {b}'); continue
        d=frames(p); t=sorted(pts(p,'v:0')); at=pts(p,'a:0')
        idx=[int(np.argmin(((src-x)**2).sum(1))) for x in d]
        off=[round((t[i]-(sp[j]-sp[0]))*1000) if j<len(sp) else None for i,j in enumerate(idx) if i<len(t)]
        out.append(f'{f:9} seg{k} n={len(d)} src {idx[0]}..{idx[-1]} t={t[0]:.3f}..{t[-1]:.3f} offset ms {min(off)}..{max(off)} audio {at[0]:.3f}..{at[-1]:.3f}' if at else f'{f} seg{k} n={len(d)} src {idx[0]}..{idx[-1]} NO AUDIO')
    return '\n'.join(out)
if __name__=='__main__':
    J=[(f,'-qh180r500',s) for f,s in [('a.ts',(3,1,7)),('hevc.ts',(3,1)),('mpeg2.ts',(3,1)),('wrap.ts',(3,1)),('two.ts',(3,1)),('dts.m2ts',(3,1)),('splice.ts',(11,8,1)),('dvb.ts',(2,1))]]
    with cf.ThreadPoolExecutor(2) as x:
        for r in x.map(job,J): print(r,flush=True)
