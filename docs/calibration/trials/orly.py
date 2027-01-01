import csv,glob,json,os,sys,collections,random,statistics as st
S=os.environ['TRIALS']; O=S+'/ory'; RAW='data/noise-stations/orly/raw'; sys.path.insert(0,S+'/calib/old/.claude/skills/reality-check')
import passes as P,events,networks,bruitparif_events as E
med=st.median; how=networks.events_network('CDG')[2]
cal={r['aircraft']:r for r in csv.DictReader(open('reference/noise-calibration/calibration.csv'))}
DAYS=sorted({os.path.basename(f)[:10] for f in glob.glob(RAW+'/*.json')}); M=collections.defaultdict(list)
for f in glob.glob(O+'/passes/*passes.csv'):
    for n,r in enumerate(csv.DictReader(open(f))):
        d=r['utc'][:10]
        if r['phase']=='departure' and r['utc'][11:13]>='10' and d in('2026-01-07','2026-10-07','2026-07-10') and not os.path.exists(f'data/adsb.lol/{__import__("datetime").date.fromisoformat(d)+__import__("datetime").timedelta(1)}/SHA256SUMS'): continue
        t,a=r['proxy'].split('/')
        M[r['point'],d].append({'address':r['address'],'flight':(f,n),'number':0,'level':float(r['lamax_db']),'sel':float(r['sel_db']),'distance':float(r['distance_m']),'instant':E.at(r['utc']).timestamp(),'aircraft':t,'anp':a,'phase':r['phase']})
HEARD={}
for s in ('CHAMPLAN','YERRES','SUCY'):
    for d in DAYS:
        ev=json.load(open(f'{RAW}/{d}-{s}.json'))['opendata']['noise_event']; t0=events.day_start(d)
        e=sorted(({'start':E.at(x['start_ts']).timestamp(),'peak':E.at(x['max_ts']).timestamp(),'end':E.at(x['end_ts']).timestamp(),'level_db':x['la_max'],'energy_db':x['lae'],'aircraft':x['class_id']==E.AIRCRAFT_CLASS} for x in ev),key=lambda x:x['peak'])
        # The hours of the station were not asked for: an hour with an event is taken as measured.
        HEARD[s,d]={'id':s,'events':e,'hours_measured':sorted({int((x['peak']-t0)//3600) for x in e if 0<=x['peak']-t0<86400}),'threshold_db':E.THRESHOLD_DB,'held_s':0}
def run(shift):
    late=[(*x,d,s) for (s,d),h in HEARD.items() for x in P.lateness(sorted(M[s,d],key=lambda p:p['instant']),h,events.day_start(d))]; clock=P.clocks(late); R=[]
    for (s,d),h in HEARD.items():
        for r in P.match_station(sorted(M[s,d],key=lambda p:(p['instant'],p['address'])),h,events.day_start(d),how,clock(s,d)+shift): R.append({**r,'station':s,'airport':s,'date':d})
    return R
R=run(0); print('status',collections.Counter(r['status'] for r in R)); print('clock moved 7 min',collections.Counter(r['status'] for r in run(420)))
G=P.well_recorded(R)
def show(n,v):
    v=[r for r in v if 'gap_energy' in r or 'expected_gap' in r]
    if len(v)<15: return
    e=[r for r in v if 'gap_energy' in r]; D=collections.defaultdict(list); [D[r['date']].append(r['gap_energy']) for r in e]; k=list(D); rnd=random.Random(1)
    b=sorted(med([y for q in rnd.choices(k,k=len(k)) for y in D[q]]) for _ in range(1000)); c=lambda r:float(cal[r['anp']][r['phase']+'_db']) if r['anp'] in cal else 0
    print(f"{n:24s}{len(v):5d} dist {med(r['distance'] for r in v):4.0f} peak {med(map(P.gap_of,v)):+.1f} ENERGY {med(r['gap_energy'] for r in e):+.1f} [{b[25]:+.1f},{b[974]:+.1f}] {len(k)}d | calibrated peak {med(P.gap_of(r)+c(r) for r in v):+.1f} energy {med(r['gap_energy']+c(r) for r in e):+.1f}")
for ph in ('approach','departure'):
    show(ph.upper(),[r for r in G if r['phase']==ph])
    for s in ('CHAMPLAN','YERRES','SUCY'):
        v=[r for r in G if r['phase']==ph and r['station']==s]; show('  '+s,v)
        for t,_ in collections.Counter(r['aircraft'] for r in v).most_common(5): show(f'    {t}',[r for r in v if r['aircraft']==t])
print('recorded, passes under 1 km, before the 80 % rule'); 
for s in ('CHAMPLAN','YERRES','SUCY'):
    for ph in ('approach','departure'):
        v=[r for r in R if r['station']==s and r['phase']==ph and r['distance']<1000 and r['status'] in('matched','unrecorded')]
        if v: print(' ',s,ph,len(v),'%.0f %%'%(100*sum(r['status']=='matched' for r in v)/len(v)),'dist %.0f'%med(r['distance'] for r in v))
