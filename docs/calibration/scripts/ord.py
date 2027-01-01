"""Chicago: the events are given to the minute. Rules fixed before any pass was computed there.
A pass (under 3 km) is kept when no other within 90 s of its expected instant is louder than it less 10 dB; its event is the only one of the
monitor whose peak minute holds the expected instant, to 10 s; two or more: masked. None: not recorded, the threshold being the 1 % quantile of
the peaks of the monitor over the week. An hour in which the monitor gives no event at all is left out. Monitors in doubt left out: 1 10 16 19 22 24 30."""
import os,sys,csv,glob,pickle,bisect,collections
from datetime import datetime,timezone
from zoneinfo import ZoneInfo
S=os.environ['CALIBRATION']+'/'; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import gaps
P=gaps.P; Z=ZoneInfo('America/Chicago'); DOUBT={1,10,16,19,22,24,30}
at=lambda x:datetime.strptime(x,'%m/%d/%Y %H:%M').replace(tzinfo=Z).timestamp()
E=collections.defaultdict(list); seen=set()
def read(days):
    for f in sorted(glob.glob('data/noise-stations/chicago-ord/raw/ORD_[Ss]ingle_[Ee]vent_*.txt')):
        for r in list(csv.reader(open(f),delimiter='\t'))[1:]:
            if len(r)<7 or not r[0].strip() or int(r[0]) in DOUBT: continue
            k=tuple(r[:7])
            if k in seen: continue
            seen.add(k); E['O%02d'%int(r[0])].append((at(r[2]),float(r[3]),float(r[6]),float(r[4]),r[7] if len(r)>7 else ''))
    for v in E.values(): v.sort()
def match(days):
    read(days); rows=[]
    for d in days:
        for st,passes in gaps.load('ORD',d).items():
            ev=E.get(st)
            if not ev: continue
            T=[e[0] for e in ev]
            exp=sorted((p['instant']+p['distance']/340,i) for i,p in enumerate(passes)); X=[x for x,_ in exp]
            day0=datetime.fromisoformat(d+'T00:00+00:00').timestamp()
            week=sorted(e[1] for e in ev if day0-3*86400<=e[0]<day0+4*86400 and e[4]=='Aircraft')
            if len(week)<100: continue
            thr=week[len(week)//100]
            for t,i in exp:
                p=passes[i]; r={**p,'station':st,'airport':'ORD','date':d,'expected':t}
                if p['distance']>P.FAR_M or not day0+300<=t<day0+86100: continue
                if any(passes[j]['level']>p['level']-10 for x,j in exp[bisect.bisect_left(X,t-90):bisect.bisect_right(X,t+90)] if j!=i): continue
                h=t//3600*3600
                if bisect.bisect_left(T,h)==bisect.bisect_left(T,h+3600): continue
                near=ev[bisect.bisect_right(T,t-70):bisect.bisect_right(T,t+10)]
                if len(near)==1 and near[0][4]=='Aircraft':
                    e=near[0]; r.update(status='matched',measured=e[1],gap=p['level']-e[1])
                    r['gap_energy']=p['sel']+P.share_within(p['sel'],p['level'],e[3]/2,e[3]/2)-e[2]
                    if e[1]<thr: r['status']='unrecorded'; r.pop('gap'); r.pop('gap_energy'); r['gap_above']=p['level']-thr
                elif near: continue
                else: r.update(status='unrecorded',gap_above=p['level']-thr)
                rows.append(r)
    return rows
if __name__=='__main__':
    days=sys.argv[2:]; rows=match(days); pickle.dump(rows,open(sys.argv[1],'wb')); print('ORD',len(days),'days',collections.Counter(r['status'] for r in rows))
