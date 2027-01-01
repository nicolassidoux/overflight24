import csv,os,sys,pickle,collections,random,math,statistics as st
S=os.environ['TRIALS']; sys.path.insert(0,'docs/calibration/trials'); import contextlib,io
with contextlib.redirect_stdout(io.StringIO()): import speed as V
P=V.P; med=st.median; cal={r['aircraft']:r for r in csv.DictReader(open('reference/noise-calibration/calibration.csv'))}
c=lambda anp,ph:float(cal[anp][ph+'_db']) if anp in cal else 0
def ci(v,f=med,n=500):
    by=collections.defaultdict(list); [by[x[0]].append(x[1]) for x in v]; k=list(by); rnd=random.Random(1)
    b=sorted(f([y for q in rnd.choices(k,k=len(k)) for y in by[q]]) for _ in range(n)); return b[int(.025*n)],b[int(.975*n)]
X=[]
sys.path.insert(0,'docs/calibration/scripts'); os.environ['CALIBRATION']=S+'/calib'; import fit
for f in ('cdg','hnd','msp','ord'):
    for r in fit.good(['y_'+f]): X.append((r['airport'],r['phase'],r['date'],r['station'],r['aircraft'].split('/')[1],P.gap_of(r),r.get('gap_energy'),r['distance']))
for r in V.ory.G: X.append(('ORY',r['phase'],r['date'],r['station'],r['anp'],P.gap_of(r),r.get('gap_energy'),r['distance']))
L={}
import glob
for f in glob.glob(S+'/lis/passes/*passes.csv'):
    for r in csv.DictReader(open(f)): L[round(float(r['lamax_db']),2),round(float(r['sel_db']),2)]=r['proxy'].split('/')[1]
for x in V.lis.K: X.append(('LIS',x['phase'],x['day'],'LIS1',L[round(x['l'],2),round(x['e'],2)],x['gs'],x['ge'],x['d']))
print('airport phase passes days stations distance | peak | energy [95 %, days drawn again] | calibrated peak, energy')
for ph in ('approach','departure'):
    for a in ('CDG','ORY','LIS','HND','MSP','ORD'):
        v=[x for x in X if x[0]==a and x[1]==ph]; e=[x for x in v if x[6] is not None]; lo,hi=ci([(x[2],x[6]) for x in e])
        print(f"{a} {ph:9s} {len(v):6d} {len({x[2] for x in v}):3d}d {len({x[3] for x in v}):3d}s {med(x[7] for x in v):5.0f} m | {med(x[5] for x in v):+.1f} | {med(x[6] for x in e):+.1f} [{lo:+.1f}, {hi:+.1f}] | {med(x[5]+c(x[4],ph) for x in v):+.1f} {med(x[6]+c(x[4],ph) for x in e):+.1f}")
for a in ('CDG','ORY'):
    for s in sorted({x[3] for x in X if x[0]==a}):
        e=[x for x in X if x[0]==a and x[3]==s and x[1]=='approach' and x[6] is not None]
        if len(e)>30: print(' ',a,s,len(e),'%.0f m'%med(x[7] for x in e),'%+.1f'%med(x[6] for x in e),'[%+.1f, %+.1f]'%ci([(x[2],x[6]) for x in e]))
# spread of the stations, approaches, 100 passes or more
m={}
for k in {(x[0],x[3]) for x in X}:
    v=[x[6] for x in X if (x[0],x[3])==k and x[1]=='approach' and x[6] is not None]
    if len(v)>=100: m[k]=med(v)
for a in ('MSP','ORD'): q=sorted(v for k,v in m.items() if k[0]==a); print(a,'stations',len(q),'from %+.1f to %+.1f, standard deviation %.1f'%(q[0],q[-1],st.stdev(q)))
