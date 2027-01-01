"""The choices of the calibration, on the LEARN days alone."""
import os,sys,pickle,statistics as st,collections,math
S=os.environ['CALIBRATION']+'/'
sys.path.insert(0,S+'old/.claude/skills/reality-check')
import passes as P
med=st.median
from datetime import date,timedelta
CUT=lambda d:not os.path.exists(f'data/adsb.lol/{date.fromisoformat(d)+timedelta(1)}/SHA256SUMS')
def light(r):
    """A departure whose trip may be cut at midnight, for want of the next day."""
    return r['phase']=='departure' and r['instant']%86400>=36000 and CUT(r['date'])
def good(files):
    rows=[r for f in files for r in pickle.load(open(S+f'{f}.pickle','rb'))]
    return P.well_recorded([r for r in rows if not(r['airport']=='MSP' and r['station']=='M28') and not light(r)])
ty=lambda r:(r['aircraft'],r['phase'])
def groups(rows,key):
    h=collections.defaultdict(list)
    for r in rows: h[key(r)].append(r)
    return h
FEW=10
def pooled(rows,g=P.gap_of): return {k:med(map(g,v)) for k,v in groups(rows,ty).items() if len(v)>=FEW}
def by_airport(rows,g=P.gap_of):
    """The mean of the medians of the airports, each weighing as many passes as it has up to 100."""
    out={}
    for k,v in groups(rows,ty).items():
        if len(v)<FEW: continue
        a=[(min(len(x),100),med(map(g,x))) for x in groups(v,lambda r:r['airport']).values()]
        out[k]=sum(n*m for n,m in a)/sum(n for n,_ in a)
    return out
def phase_value(t):
    """What an aircraft not measured takes: the median of the values of the aircraft measured."""
    return {p:med([v for (a,q),v in t.items() if q==p]) for p in ('departure','approach')}
FORMS={'none':(None,None),'pooled, others 0':(pooled,0),'pooled, others the phase':(pooled,1),'by airport, others 0':(by_airport,0),'by airport, others the phase':(by_airport,1)}
def apply(form,rows):
    f,other=FORMS[form]
    if f is None: return lambda r:0.0
    t=f(rows); o=phase_value(t) if other else {'departure':0.0,'approach':0.0}
    return lambda r:t.get(ty(r),o[r['phase']])
def judge(rows,out):
    parts=sorted({out(r) for r in rows}); res={}
    for n in FORMS:
        left=[];by={}
        for p in parts:
            c=apply(n,[r for r in rows if out(r)!=p]); x=[(r,P.gap_of(r)-c(r)) for r in rows if out(r)==p]; left+=x
            for ph in ('departure','approach'):
                v=[a for r,a in x if r['phase']==ph]
                if len(v)>=20: by[p,ph]=med(v)
        res[n]=(med(abs(a) for _,a in left),med(map(abs,by.values())),max(by.values(),key=abs),by)
    return res
if __name__=='__main__':
    R=good(sys.argv[1:]); print(len(R),'passes well recorded',collections.Counter((r['airport'],r['phase']) for r in R))
    for ap in sorted({r['airport'] for r in R}):
        for ph in ('approach','departure'):
            v=[r for r in R if r['airport']==ap and r['phase']==ph]
            if v: print(ap,ph,len(v),'peak %+.2f'%med(map(P.gap_of,v)),'energy %+.2f'%med(r['gap_energy'] for r in v if 'gap_energy' in r),'distance %d'%med(r['distance'] for r in v))
    for t,o in (('a day out',lambda r:r['airport']+r['date']),('an airport out',lambda r:r['airport']),('an aircraft out',lambda r:r['aircraft'])):
        print('==',t)
        for n,(a,m,w,by) in judge(R,o).items(): print(f'  {n:30s} a pass {a:.2f}  a part: middle {m:.2f} worst {w:+.1f}',{' '.join(k):round(v,1) for k,v in by.items()} if len(by)<7 else '')
    a,b=pooled(R),by_airport(R); g=groups(R,ty); print('aircraft phase n pooled by_airport | airports')
    for k in sorted(a,key=lambda k:(k[1],-len(g[k]))): print(f'{k[0]:14s}{k[1]:10s}{len(g[k]):6d} {a[k]:+.1f} {b[k]:+.1f} |',{p:(len(v),round(med(map(P.gap_of,v)),1)) for p,v in groups(g[k],lambda r:r['airport']).items()})
