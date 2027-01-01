import os,json,sys,csv,math
D='data/noise-stations/'
S=os.environ['CALIBRATION']+'/'
src={'MSP':('minneapolis-msp','2026-07-14'),'CDG':('bruitparif-events','2026-07-10'),'HND':('tokyo-hnd','2026-11-18')}
C={'MSP':(44.88,-93.2217),'CDG':(49.0097,2.5626),'HND':(35.5523,139.78),'ORD':(41.9786,-87.9048)}
def km(a,b): return math.hypot((a[1]-b[1])*math.cos(math.radians(a[0]))*111.32,(a[0]-b[0])*110.57)
pts={k:[(s['id'],s['lat'],s['lon']) for s in json.load(open(D+f'{n}/events/{d}.json'))['stations']] for k,(n,d) in src.items()}
pts['ORD']=[('O%02d'%int(r['monitor']),float(r['lat']),float(r['lon'])) for r in csv.DictReader(open(S+'old/docs/tickets/OVER-64/feasibility/ord-monitors.csv'))]
for k,v in pts.items():
    with open(S+f'points-{k}.csv','w') as f:
        f.write('name,lat,lon\n'+''.join(f'{a},{b},{c}\n' for a,b,c in v))
    print(k,len(v),'farthest km',round(max(km(C[k],p[1:]) for p in v),1))
