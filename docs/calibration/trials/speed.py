import random,csv,glob,os,sys,math,pickle,collections,contextlib,io,importlib.util as U,statistics as st
from datetime import datetime,timezone
S=os.environ['TRIALS']; med=st.median
def load(n,p):
    sp=U.spec_from_file_location(n,p); m=U.module_from_spec(sp)
    with contextlib.redirect_stdout(io.StringIO()): sp.loader.exec_module(m)
    return m
ory=load('ory','docs/calibration/trials/orly.py'); P=ory.P; F={}
for f in glob.glob(S+'/flown/*passes.csv'):
    for r in csv.DictReader(open(f)):
        x=r['proxy'].split('/')
        if len(x)==9: F[os.path.basename(f)[:3],r['point'],r['address'],r['utc'][:16]]=(float(x[2])*1.944,x[1],float(r['lamax_db']),float(r['sel_db']))
key=lambda t:datetime.fromtimestamp(t,timezone.utc).strftime('%Y-%m-%dT%H:%M'); R=[]
def add(a,rows):
    for r in rows:
        if r['phase']!='approach' or 'gap_energy' not in r: continue
        k=F.get((a,r['station'],r['address'],key(r['instant'])))
        if k and k[0]>60: R.append(dict(a=a,day=r['date'],s=r['station'],t=r['aircraft'].split('/')[0],p=k[1],v=math.log2(min(max(k[0],110),200)/140),en=r['gap_energy'],pk=r['gap'],kt=k[0],d=r['distance']))
for a,f in (('CDG','y_cdg'),('MSP','y_msp'),('ORD','y_ord')): add(a,[r for r in P.well_recorded(pickle.load(open(f'{S}/calib/{f}.pickle','rb'))) if r['station']!='M28'])
add('ORY',ory.G)
lis=load('check','docs/calibration/trials/lisbon.py'); L={(round(v[2],2),round(v[3],2)):v for k,v in F.items() if k[0]=='LIS'}
for x in lis.K:
    v=L.get((round(x['l'],2),round(x['e'],2)))
    if v and x['phase']=='approach': R.append(dict(a='LIS',day=x['day'],s='LIS1',t=x['type'],p=v[1],v=math.log2(min(max(v[0],110),200)/140),en=x['ge'],pk=x['gs'],kt=v[0],d=x['d']))
print(len(R),'approaches',dict(collections.Counter(r['a'] for r in R)))
def G(rows,k):
    h=collections.defaultdict(list); [h[k(r)].append(r) for r in rows]; return h
def slope(rows,g):
    a=b=0
    for v in G(rows,lambda r:(r['s'],r['t'])).values():
        if len(v)<20: continue
        mx=st.fmean(r['v'] for r in v); my=st.fmean(r[g] for r in v); a+=sum((r['v']-mx)*(r[g]-my) for r in v); b+=sum((r['v']-mx)**2 for r in v)
    return a/b if b else None
def values(rows,g,k):
    out={}
    for p,v in G(rows,lambda r:r['p']).items():
        if len(v)<10: continue
        m=[(min(len(x),100),med(r[g]-k*r['v'] for r in x)) for x in G(v,lambda r:r['a']).values()]; out[p]=sum(n*y for n,y in m)/sum(n for n,_ in m)
    return out,med(out.values())
T=('CDG','MSP','ORD','ORY')
for g,n in (('en','ENERGY'),('pk','PEAK')):
    print('\n'+n,'k by airport (dB for twice the speed):',{a:round(slope([r for r in R if r['a']==a],g),1) for a in T},'all',round(slope([r for r in R if r['a'] in T],g),1))
    for a in T:
        by=G([r for r in R if r['a']==a],lambda r:(r['s'],r['day'])); q=list(by); rnd=random.Random(1)
        b=[slope([r for k in rnd.choices(q,k=len(q)) for r in by[k]],g) for _ in range(400)]; b=sorted(x for x in b if x is not None); print(f'    {a}: 95 %, the days of the stations drawn again: {b[len(b)//40]:+.1f} to {b[-len(b)//40]:+.1f}, {len(b)} draws of 400 with a group large enough')
    tot=collections.defaultdict(list)
    for out in T+('LIS',):
        tr=[r for r in R if r['a'] in T and r['a']!=out]; te=[r for r in R if r['a']==out]; line=[]
        for form in 'AB':
            k=slope(tr,g) if form=='B' else 0; val,o=values(tr,g,k); left=[(r,r[g]-k*r['v']-val.get(r['p'],o)) for r in te]
            h=collections.defaultdict(list); [h[r['s'],r['p']].append(x) for r,x in left]; m=[abs(med(v)) for v in h.values() if len(v)>=20]
            tot[form].append(st.fmean(m)) if out!='LIS' else None; line.append(f"{form} {st.fmean(m):.2f} (groups {len(m)}, median {med(x for _,x in left):+.1f}, a pass {med(abs(x) for _,x in left):.2f})")
        print(f'  {out} left out: ','   '.join(line))
    print('  SCORE  A %.2f  B %.2f  gain %+.2f dB'%(st.fmean(tot['A']),st.fmean(tot['B']),st.fmean(tot['A'])-st.fmean(tot['B'])))
