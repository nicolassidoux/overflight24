"""The frozen table judged on days never opened. usage: exam.py calibration.csv pickle..."""
import os,sys,csv,collections,statistics as st
import importlib.util
S=os.environ['CALIBRATION']+'/'; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import fit
P=fit.P; C={}
for r in csv.DictReader(open(sys.argv[1])): C[r['aircraft'],'departure']=float(r['departure_db']); C[r['aircraft'],'approach']=float(r['approach_db'])
R=fit.good(sys.argv[2:]); med=st.median; print(len(R),'passes; without a value:',sum(fit.ty(r) not in C for r in R))
def show(name,key):
    print('==',name)
    for k,v in sorted(fit.groups(R,key).items()):
        if len(v)<30: continue
        a=[P.gap_of(r) for r in v]; b=[P.gap_of(r)+C.get(fit.ty(r),0) for r in v]; e=[(r['gap_energy'],r['gap_energy']+C.get(fit.ty(r),0)) for r in v if 'gap_energy' in r]
        print(f"  {' '.join(k):28s}{len(v):6d}  published {med(a):+.1f} (size {med(map(abs,a)):.1f})  calibrated {med(b):+.1f} (size {med(map(abs,b)):.1f})  energy {med(x for x,_ in e):+.1f} -> {med(x for _,x in e):+.1f}")
show('airport, phase',lambda r:(r['airport'],r['phase']))
show('airport',lambda r:(r['airport'],))
for ap in sorted({r['airport'] for r in R}):
    d=[v for v in fit.groups([r for r in R if r['airport']==ap],lambda r:(r['date'],r['phase'])).values() if len(v)>=20]
    x=[med(map(P.gap_of,v)) for v in d]; y=[med(P.gap_of(r)+C.get(fit.ty(r),0) for r in v) for v in d]
    print(ap,'a day and phase: published middle %.2f worst %+.1f; calibrated middle %.2f worst %+.1f'%(med(map(abs,x)),max(x,key=abs),med(map(abs,y)),max(y,key=abs)))
if len(sys.argv)==3: show('aircraft, phase',fit.ty)
