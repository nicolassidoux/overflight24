import csv,glob,math,os,bisect,collections,random,sys,statistics as st
from datetime import datetime,timezone
A=os.environ['TRIALS']+'/more'; med=st.median; en=lambda l:10**(l/10); db=lambda x:10*math.log10(x)
cal={r['aircraft']:r for r in csv.DictReader(open('reference/noise-calibration/calibration.csv'))}
S=[];R=[]
for f in glob.glob(A+'/passes/*passes.csv'):
    d=os.path.basename(f)[4:14]
    for r in csv.DictReader(open(f'{A}/dnms/{d}-69609.csv'),delimiter=';'):
        if r['noise_LAeq'] and r['noise_LA_max']: S.append((datetime.fromisoformat(r['timestamp']).replace(tzinfo=timezone.utc).timestamp(),float(r['noise_LAeq']),float(r['noise_LA_max'])))
    for r in csv.DictReader(open(f)):
        if r['utc'][:10]!=d: continue
        t,a=r['proxy'].split('/'); c=cal.get(a)
        R.append(dict(t=datetime.fromisoformat(r['utc'].replace('Z','+00:00')).timestamp()+float(r['distance_m'])/340,d=float(r['distance_m']),l=float(r['lamax_db']),e=float(r['sel_db']),type=t,phase=r['phase'],day=d,c=float(c[r['phase']+'_db']) if c else 0))
S.sort();R.sort(key=lambda r:r['t']);T=[s[0] for s in S]
def cut(a,b): return S[bisect.bisect_left(T,a):bisect.bisect_right(T,b)]
def take(shift=0,off=0):
    out=[];c=collections.Counter()
    for i,r in enumerate(R):
        if r['d']>=1000: continue
        if any(abs(q['t']-r['t'])<60 and q['l']>r['l']-10 for q in R[max(0,i-20):i+21] if q is not r): c['not alone']+=1; continue
        t=r['t']+shift+off; w=cut(t-30,t+35); b=cut(t-150,t-40)+cut(t+45,t+150)
        if len(w)<5 or len(b)<12: c['no measure']+=1; continue
        bg=med(x[1] for x in b); m=max(w,key=lambda x:x[2])
        if m[2]<bg+10: c['not heard']+=1; continue
        dt=(w[-1][0]-w[0][0])/(len(w)-1); sel=db(max(sum((en(x[1])-en(bg))*dt for x in w),1)); c['kept']+=1
        out.append({**r,'pk':m[2],'late':m[0]-r['t'],'gp':r['l']-m[2],'ge':r['e']-sel,'bg':bg})
    return out,c
K,c=take(); print(c,'| clock moved 7 min:',take(420)[1])
def show(n,v):
    if len(v)<10: return
    D=collections.defaultdict(list);[D[x['day']].append(x['ge']) for x in v]; k=list(D); rnd=random.Random(1)
    b=sorted(med([y for q in rnd.choices(k,k=len(k)) for y in D[q]]) for _ in range(1000))
    print(f"{n:16s}{len(v):4d} dist {med(x['d'] for x in v):4.0f} measured {med(x['pk'] for x in v):.1f} bg {med(x['bg'] for x in v):.0f} peak {med(x['gp'] for x in v):+.1f} ENERGY {med(x['ge'] for x in v):+.1f} [{b[25]:+.1f},{b[974]:+.1f}] calibrated {med(x['ge']+x['c'] for x in v):+.1f}  late {med(x['late'] for x in v):+.0f}s")
for ph in ('approach','departure'):
    v=[x for x in K if x['phase']==ph]; show(ph,v)
    for d in sorted({x['day'] for x in v}): show('  '+d,[x for x in v if x['day']==d])
    for a,b in ((0,200),(200,300),(300,500),(500,1000)): show(f'  {a}-{b} m',[x for x in v if a<=x['d']<b])
    for t,_ in collections.Counter(x['type'] for x in v).most_common(12): show('  '+t,[x for x in v if x['type']==t])
