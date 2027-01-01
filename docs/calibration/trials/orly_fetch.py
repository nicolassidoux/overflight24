import json,os,sys,time
S=os.environ['TRIALS']; RAW='data/noise-stations/orly/raw'
sys.path.insert(0,S+'/calib/old/.claude/skills/reality-check'); import bruitparif_events as E,bruitparif as B
from datetime import date,timedelta
B.USER_AGENT='noise comparison (non-commercial)'; os.makedirs(RAW,exist_ok=True)
for d in '2026-07-07 2026-07-08 2026-07-09 2026-07-10 2026-01-05 2026-01-06 2026-01-07 2026-10-07'.split():
    n={}
    for name,i in (('CHAMPLAN',5242),('YERRES',5141),('SUCY',4867),('LESIGNY',322),('LIMOURS',323)):
        f=f'{RAW}/{d}-{name}.json'
        if not os.path.exists(f):
            _,raw=E.get('NoiseEvents2',{'site_id':i,'from_ts':d+'T00:00:00Z','to_ts':f'{date.fromisoformat(d)+timedelta(1)}T00:00:00Z','max_noise_event_count':5000}); open(f,'wb').write(raw); time.sleep(3)
        n[name]=len(json.load(open(f))['opendata']['noise_event'])
    print(d,n,flush=True)
