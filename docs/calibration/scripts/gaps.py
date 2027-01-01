"""The passes of the program matched with the events of the stations, by the rules of the former skill (passes.py).
usage: gaps.py OUT.pickle AIRPORT events_folder day..."""
import csv,sys,re,os,math,pickle,statistics,collections,glob
from datetime import datetime,date,timedelta
S=os.environ['CALIBRATION']+'/'
sys.path.insert(0,S+'old/.claude/skills/reality-check')
import passes as P, events, networks
RUNS=collections.defaultdict(list)
for f in sorted(glob.glob(S+'passes/*passes.csv')):
    m=re.match(r'([A-Z]{3})-(\d{4}-\d\d-\d\d)T00-(\d{4}-\d\d-\d\d)T23',f.split('/')[-1]); RUNS[m[1]].append((m[2],m[3],f))
CACHE={}
def load(airport,day):
    """The passes of a day by station. The last hour of a run whose next day is not on the disk is left out: the trips are cut there."""
    (a,b,f),=[r for r in RUNS[airport] if r[0]<=day<=r[1]]
    if f not in CACHE: CACHE.clear(); CACHE[f]=list(csv.DictReader(open(f)))
    after=str(date.fromisoformat(b)+timedelta(1)); cut=day==b and not os.path.exists(f'data/adsb.lol/{after}/SHA256SUMS')
    out=collections.defaultdict(list)
    for n,r in enumerate(CACHE[f]):
        if r['utc'][:10]!=day or cut and r['utc'][11:13]=='23': continue
        out[r['point']].append({'address':r['address'],'flight':n,'number':0,'level':float(r['lamax_db']),'sel':float(r['sel_db']),'distance':float(r['distance_m']),
          'instant':datetime.fromisoformat(r['utc'].replace('Z','+00:00')).timestamp(),'aircraft':r['proxy'],'phase':r['phase']})
    for v in out.values(): v.sort(key=lambda p:(p['instant'],p['address']))
    return out
def match(airport,folder,days,shift=0.0):
    _,_,how=networks.events_network(airport); got=[]
    for d in days: got.append((d,events.read(f'{folder}/{d}.json'),load(airport,d)))
    late=[(*x,d,s['id']) for d,h,m in got for s in h['stations'] for x in P.lateness(m.get(s['id'],[]),s,events.day_start(d))]
    clock=P.clocks(late); rows=[]
    for d,h,m in got:
        for s in h['stations']:
            for r in P.match_station(m.get(s['id'],[]),s,events.day_start(d),how,clock(s['id'],d)+shift):
                rows.append({**r,'station':s['id'],'airport':airport,'date':d})
    return rows
if __name__=='__main__':
    out,airport,folder,*days=sys.argv[1:]
    rows=match(airport,folder,days); pickle.dump(rows,open(out,'wb'))
    print(airport,len(days),'days',collections.Counter(r['status'] for r in rows))
