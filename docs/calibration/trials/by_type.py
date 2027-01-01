import os,sys,collections,statistics as st
S=os.environ['TRIALS']; os.environ['CALIBRATION']=S+'/calib'; sys.path.insert(0,'docs/calibration/scripts'); import fit
P=fit.P; med=st.median; g=P.gap_of
R=fit.good(['y_cdg','y_msp','y_hnd','y_ord'])
for r in R: r['type'],r['anp']=r['aircraft'].split('/')
def G(rows,key):
    h=collections.defaultdict(list)
    for r in rows: h[key(r)].append(r)
    return h
def val(rows):
    a=[(min(len(x),100),med(map(g,x))) for x in G(rows,lambda r:r['airport']).values()]
    return sum(n*m for n,m in a)/sum(n for n,_ in a)
KA=lambda r:(r['anp'],r['phase']); KT=lambda r:(r['type'],r['anp'],r['phase'])
days=lambda v:len({(r['airport'],r['date']) for r in v})
def model(rows,n=None,d=5):
    A={k:val(v) for k,v in G(rows,KA).items() if len(v)>=10}
    o={p:med([v for (a,q),v in A.items() if q==p]) for p in ('departure','approach')}
    T={} if n is None else {k:val(v) for k,v in G(rows,KT).items() if len(v)>=n and days(v)>=d}
    return lambda r:T.get(KT(r),A.get(KA(r),o[r['phase']]))
FORMS={'none':0,'AIRCRAFT':None,'TYPE 30':30,'TYPE 50':50,'TYPE 100':100,'TYPE 200':200,'TYPE 500':500}
cnt=G(R,KT); mixed={k for k,v in G([v[0] for v in cnt.values() if len(v)>=100],KA).items() if len(v)>=2}
def judge(part):
    parts=sorted({part(r) for r in R}); left={n:[] for n in FORMS}
    for p in parts:
        tr=[r for r in R if part(r)!=p]; te=[r for r in R if part(r)==p]
        for n,k in FORMS.items():
            f=(lambda r:0.0) if n=='none' else model(tr,k); left[n]+=[(r,g(r)-f(r)) for r in te]
    for n,l in left.items():
        h=collections.defaultdict(list)
        for r,x in l: h[(r['airport'],*KT(r))].append(x)
        h={k:abs(med(v)) for k,v in h.items() if len(v)>=20}; m=[v for k,v in h.items() if (k[2],k[3]) in mixed]
        print(f'  {n:10s} score {st.mean(h.values()):.3f} ({len(h)} groups)  mixed only {st.mean(m):.3f} ({len(m)})  a pass {med(abs(x) for _,x in l):.2f}')
if __name__=='__main__':
    print(len(R),'passes well recorded',dict(collections.Counter((r['airport'],r['phase']) for r in R)))
    order={d:i for i,d in enumerate(sorted({(r['airport'],r['date']) for r in R}))}
    print('== days left out (10 folds)'); judge(lambda r:order[r['airport'],r['date']]%10)
    print('== an airport left out'); judge(lambda r:r['airport'])
    print('== types of one ANP aircraft, at one airport (median gap, passes, days)')
    for k,v in sorted(G(R,lambda r:(r['anp'],r['phase'],r['airport'])).items()):
        t={a:x for a,x in G(v,lambda r:r['type']).items() if len(x)>=30}
        if len(t)>1: print(' ',*k,'|','  '.join(f"{a} {med(map(g,x)):+.1f} ({len(x)}, {days(x)}d)" for a,x in sorted(t.items(),key=lambda z:-len(z[1]))))
    print('== same type, airports'); 
    for k,v in sorted(G(R,KT).items()):
        t={a:x for a,x in G(v,lambda r:r['airport']).items() if len(x)>=30}
        if len(t)>1: print(' ',*k,'|','  '.join(f"{a} {med(map(g,x)):+.1f} ({len(x)})" for a,x in t.items()))
