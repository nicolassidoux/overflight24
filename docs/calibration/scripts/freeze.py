import os,csv,sys
S=os.environ['CALIBRATION']+'/'; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import fit
R=fit.good(['hnd','msp','cdg']); t=fit.by_airport(R); o=fit.phase_value(t); g=fit.groups(R,fit.ty)
rows=[r for r in csv.reader(open('reference/cnossos-eu-anp/I-2_aircraft.csv'))][1:]
f=open('reference/noise-calibration/calibration.csv','w',newline=''); w=csv.writer(f,lineterminator='\n')
w.writerow(['aircraft','departure_db','approach_db','departure_passes','approach_passes','departure_airports','approach_airports'])
used=set()
for r in rows:
    if r[2]!='Jet': continue
    k=[(r[0],p) for p in ('departure','approach')]; used|=set(k)
    v=[-t.get(x,o[x[1]]) for x in k]; n=[len(g.get(x,[])) if x in t else 0 for x in k]
    a=[' '.join(sorted({q['airport'] for q in g.get(x,[])})) if x in t else '' for x in k]
    w.writerow([r[0]]+['%.1f'%(round(x,1)+0) for x in v]+n+a)
print('phase values',o,'| measured not in the table:',[k for k in t if k not in used])
