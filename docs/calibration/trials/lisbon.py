import csv,glob,io,math,os,sys,zipfile,collections,statistics as st,random
L=os.environ['TRIALS']+'/lis'; RAW='data/noise-stations/lisbon/raw'; from datetime import datetime,timezone
sys.path.insert(0,os.environ['TRIALS']+'/calib/old/.claude/skills/reality-check'); import passes as P
med=st.median; DAYS='2026-11-17 2026-11-18 2026-11-21 2026-11-30 2026-12-11 2026-12-15'.split()
S={}
for z in glob.glob(RAW+'/*.zip'):
    with zipfile.ZipFile(z) as f:
        r=csv.DictReader(io.TextIOWrapper(f.open(f.namelist()[0]))); 
        T=[(float(x['timestamp']),float(x['spl_db'])) for x in r if x['date'] in DAYS and x['spl_db']]
        # A reading every 1.1 s: each second takes the nearest, if within 1.2 s.
        near={}
        for t,v in T:
            for k in (math.floor(t)-1,math.floor(t),math.floor(t)+1,math.floor(t)+2):
                if abs(k-t)<=1.2 and (k not in near or abs(k-t)<near[k][0]): near[k]=(abs(k-t),v)
        S.update({k:v for k,(_,v) in near.items()})
print(len(S),'seconds', len(S)/86400/len(DAYS))
R=[]
for f in glob.glob(L+'/passes/*passes.csv'):
    for r in csv.DictReader(open(f)):
        if r['utc'][:10] in DAYS: R.append({'t':datetime.fromisoformat(r['utc'].replace('Z','+00:00')).timestamp()+float(r['distance_m'])/340,'d':float(r['distance_m']),'l':float(r['lamax_db']),'e':float(r['sel_db']),'type':r['proxy'].split('/')[0],'phase':r['phase'],'day':r['utc'][:10]})
R.sort(key=lambda r:r['t']); why=collections.Counter(); K=[]
db=lambda x:10*math.log10(x); en=lambda l:10**(l/10)
def take(shift):
    out=[]; c=collections.Counter()
    for i,r in enumerate(R):
        if r['d']>=1000: continue
        if any(abs(q['t']-r['t'])<60 and q['l']>r['l']-10 for q in R[max(0,i-15):i+16] if q is not r): c['not alone']+=1; continue
        t=r['t']+shift; w=[(s,S[s]) for s in range(int(t-20),int(t+21)) if s in S]
        b=[S[s] for s in list(range(int(t-120),int(t-40)))+list(range(int(t+40),int(t+120))) if s in S]
        if len(w)<38 or len(b)<120: c['no measure']+=1; continue
        bg=med(b); s0,pk=max(w,key=lambda x:x[1])
        if pk<bg+10 or abs(s0-t)>8: c['not heard']+=1; continue
        sl=0;slow=0
        for s in range(int(t-20),int(t+21)):
            sl+= (en(S.get(s,bg))-sl)*(1-math.exp(-1)); slow=max(slow,sl)
        a=s0
        while S.get(a-1,0)>=pk-10 and s0-a<20: a-=1
        z=s0
        while S.get(z+1,0)>=pk-10 and z-s0<20: z+=1
        sel=db(sum(max(en(S[s])-en(bg),1) for s in range(a,z+1))); c['kept']+=1
        out.append({**r,'pk':pk,'gp':r['l']-pk,'gs':r['l']-db(slow),'ge':r['e']+P.share_within(r['e'],r['l'],s0-a+.5,z-s0+.5)-sel,'late':s0-t,'dur':z-a+1})
    return out,c
K,c=take(0); print(c,'| clock moved 7 min:',take(420)[1])
def ci(v,days):
    d=collections.defaultdict(list); [d[x].append(y) for x,y in zip(days,v)]; k=list(d); rnd=random.Random(1)
    m=sorted(med([y for q in rnd.choices(k,k=len(k)) for y in d[q]]) for _ in range(2000)); return m[50],m[1949]
def show(n,v):
    if len(v)<10: return
    e=[x['ge'] for x in v]; a,b=ci(e,[x['day'] for x in v])
    print(f"{n:28s}{len(v):5d}  dist {med(x['d'] for x in v):4.0f}  measured {med(x['pk'] for x in v):.1f}  peak {med(x['gp'] for x in v):+.1f}  slow {med(x['gs'] for x in v):+.1f}  ENERGY {med(e):+.1f} [{a:+.1f},{b:+.1f}]  late {med(x['late'] for x in v):+.1f}s dur {med(x['dur'] for x in v)}")
for ph in ('approach','departure'):
    v=[x for x in K if x['phase']==ph]; show(ph,v)
    for d in DAYS: show('  '+d,[x for x in v if x['day']==d])
    for t,_ in collections.Counter(x['type'] for x in v).most_common(14): show('  '+t,[x for x in v if x['type']==t])
