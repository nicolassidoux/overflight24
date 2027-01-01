import sys,os
S=os.environ['CALIBRATION']+'/'; R='data/noise-stations/'
sys.path.insert(0,S+'old/.claude/skills/reality-check')
import events,macnoms,bruitparif_events
for mod,name,days in ((bruitparif_events,'bruitparif-events','01-09 01-10 01-12 01-14 01-22 01-23 01-26 01-28 01-30 07-02 07-04 07-17 07-19 07-20 07-22 07-25 07-27 07-29'),(macnoms,'minneapolis-msp','01-03 01-05 01-08 01-10 01-13 01-15 01-18 07-02 07-04 07-06 07-20 07-21 07-23 07-25 07-27 07-29')):
    for d in days.split():
        try:
            doc=mod.events_of('2026-'+d,R+name+'/raw'); events.write(doc,f'{S}events-exam/{name}/2026-{d}.json')
            print(name,d,sum(len(s['events']) for s in doc['stations']))
        except Exception as e: print(name,d,'REFUSED',type(e).__name__,e)
