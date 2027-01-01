import csv,glob,os,sys,math,random,pickle,collections,statistics as st
from datetime import datetime,timezone
S=os.environ['TRIALS']; sys.path.insert(0,S+'/calib/old/.claude/skills/reality-check'); import passes as P
med=st.median; F={}
for f in glob.glob(S+'/flown/*passes.csv'):
    for r in csv.DictReader(open(f)):
        x=r['proxy'].split('/')
        if len(x)==9: F[os.path.basename(f)[:3],r['point'],r['address'],r['utc'][:16]]=dict(zip(('gs','h','side','vs','acc','thrust','left'),map(float,x[2:])))
def rows(a,f):
    out=[]
    for r in P.well_recorded(pickle.load(open(f'{S}/calib/{f}.pickle','rb'))):
        if r['phase']!='approach' or 'gap_energy' not in r: continue
        k=F.get((a,r['station'],r['address'],datetime.fromtimestamp(r['instant'],timezone.utc).strftime('%Y-%m-%dT%H:%M')))
        if k and k['gs']>30: out.append({'s':r['station'],'t':r['aircraft'].split('/')[0],'g':r['gap_energy'],'d':r['distance'],**k,'acc':k['acc']*1.944,'kt':k['gs']*1.944})
    return out
def solve(M,v):
    n=len(v); A=[row[:]+[y] for row,y in zip(M,v)]
    for i in range(n):
        p=max(range(i,n),key=lambda j:abs(A[j][i])); A[i],A[p]=A[p],A[i]
        for j in range(n):
            if j!=i: q=A[j][i]/A[i][i]; A[j]=[x-q*y for x,y in zip(A[j],A[i])]
    return [A[i][n]/A[i][i] for i in range(n)]
def fit(groups):
    M=[[0]*3 for _ in range(3)]; b=[0]*3
    for v in groups:
        X=[(r['acc']/10,math.log2(r['kt']),math.log2(r['d'])) for r in v]; mx=[st.fmean(c) for c in zip(*X)]; my=st.fmean(r['g'] for r in v)
        for x,r in zip(X,v):
            z=[a-m for a,m in zip(x,mx)]
            for i in range(3):
                b[i]+=z[i]*(r['g']-my)
                for j in range(3): M[i][j]+=z[i]*z[j]
    return solve(M,b)
for a,f in (('CDG','y_cdg'),('ORD','y_ord'),('MSP','y_msp')):
    R=rows(a,f); H=collections.defaultdict(list); [H[r['s'],r['t']].append(r) for r in R]; H={k:v for k,v in H.items() if len(v)>=30}
    print(f'\n== {a}: {len(R)} passes, {len(H)} groups (station, type)')
    T=[]
    for k,v in H.items():
        v=sorted(v,key=lambda r:r['acc']); n=len(v)//2; b,s=v[:n],v[-n:]
        if med(r['acc'] for r in s)-med(r['acc'] for r in b)>=5: T.append((k,len(v),med(r['g'] for r in b)-med(r['g'] for r in s),med(r['acc'] for r in b),med(r['acc'] for r in s)))
    mean=lambda T:sum(n*x for _,n,x,*_ in T)/sum(n for _,n,*_ in T); rnd=random.Random(1)
    def boot(items,stat,fun):
        by=collections.defaultdict(list); [by[stat(i)].append(i) for i in items]; k=list(by); o=[]
        for _ in range(400):
            try: o.append(fun([i for q in rnd.choices(k,k=len(k)) for i in by[q]]))
            except ZeroDivisionError: pass
        o.sort(); return o[int(.025*len(o))],o[int(.975*len(o))]
    if T:
        lo,hi=boot(T,lambda t:t[0][0],mean); print(f'  TEST 1: braking less steady {mean(T):+.2f} dB [{lo:+.2f},{hi:+.2f}], {len(T)} groups, {len({t[0][0] for t in T})} stations, {sum(t[1] for t in T)} passes; negative in {sum(t[2]<0 for t in T)}')
    c=fit(H.values()); L=list(H.items()); bs=[]
    for i in range(3): bs.append(boot(L,lambda t:t[0][0],lambda q:fit([v for _,v in q])[i]))
    for n,x,(lo,hi) in zip(('10 kt less of braking','speed x2','distance x2'),c,bs): print(f'  TEST 2: {n:22s} {x:+.2f} dB [{lo:+.2f},{hi:+.2f}]')
    print('  by station: passes, gap, distance, speed, braking, distance left')
    B=collections.defaultdict(list); [B[r['s']].append(r) for r in R]
    for s,v in sorted(B.items(),key=lambda x:med(r['left'] for r in x[1])):
        if len(v)>=40: print(f"   {s:7s}{len(v):5d} {med(r['g'] for r in v):+.1f} dB {med(r['d'] for r in v):5.0f} m {med(r['kt'] for r in v):4.0f} kt {med(r['acc'] for r in v):+5.1f} kt  {med(r['left'] for r in v)/1000:4.1f} km")
