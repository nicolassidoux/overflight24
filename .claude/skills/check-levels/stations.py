"""What the noise stations around an airport heard, one form for every network (the skill check-levels).

  stations.py AIRPORT               the days that can be compared, and those that lack something
  stations.py AIRPORT points FILE DAY...  the stations of these days, for `--points`, and the radius of the map that holds them
  stations.py AIRPORT fetch DAY...  the measures of these days of UTC, read slowly; what is on the disk is not read again

The measures are in data/noise-stations, outside git: the terms of the networks forbid publishing them."""
import collections, csv, functools, glob, gzip, io, json, math, os, re, sys, time, urllib.parse, urllib.request, zipfile
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo

ROOT = 'data/noise-stations/'
DAY_S = 86400
Event = collections.namedtuple('Event', 'start peak end level energy aircraft flank')
Station = collections.namedtuple('Station', 'lat lon hours threshold held events')
# `aircraft`: False where the network says that it is another sound. `flank`: a rise cut by a louder one, its peak is not known.
# `hours`: those of the day it measured. `threshold`: the level under which a sound leaves no event, a number or one for each
# minute. `held`: the seconds a sound has to stay at the threshold to leave one.

# How a network is matched (compare.py). `before`, `after`: where the peak is looked for around the expected instant, in s.
# Chosen by us, those of the comparisons behind docs/METHOD.md, section 11: the figures can be set side by side, but for Lisbon.
Rule = collections.namedtuple('Rule', 'before after alone minute shape', defaults=(30, False, None))
RULES = {
    'CDG': Rule(10, 10), 'ORY': Rule(10, 10), 'MSP': Rule(10, 10),
    # Every sound is in the levels: closer, and the duration within a factor of 3.
    'HND': Rule(5, 5, shape=3),
    # One terrace, 100 m under the approaches: the delays of docs/calibration/trials/lisbon.txt, not its background nor its energy.
    'LIS': Rule(8, 8, alone=60),
    # The events are given to the minute: the only one of its minute.
    'ORD': Rule(70, 10, alone=90, minute=True),
}
CENTRE = {'CDG': (49.0097, 2.5626), 'ORY': (48.7262, 2.3652), 'MSP': (44.88, -93.2217), 'HND': (35.5523, 139.78),
          'ORD': (41.9786, -87.9048), 'LIS': (38.7742, -9.1342)}


def begin(day):
    return int(datetime.fromisoformat(day + 'T00:00+00:00').timestamp())


def at(text):
    return datetime.fromisoformat(text.replace('Z', '+00:00')).timestamp()


def next_day(day, days=1):
    return str(date.fromisoformat(day) + timedelta(days))


def km(a, b):
    return math.hypot((a[1] - b[1]) * math.cos(math.radians(a[0])) * 111.32, (a[0] - b[0]) * 110.57)


def db(x):
    return 10 * math.log10(x)


# ---------------------------------------------------------------- Bruitparif, former system: Paris-CDG and Paris-Orly
# Source : Bruitparif. No commercial use without its consent. The new system is not used: it gives no event one by one, and
# reads 1.4 to 2.1 dB less than this one at the same place, not explained (docs/METHOD.md, section 11).

ORLY = {'CHAMPLAN': (5242, 48.708274, 2.273551), 'YERRES': (5141, 48.725335, 2.494561), 'SUCY': (4867, 48.755447, 2.55263)}


def bruitparif(found, start):
    events = {(e['start_ts'], e['max_ts']): Event(at(e['start_ts']), at(e['max_ts']), at(e['end_ts']), e['la_max'], e['lae'],
                                                  e['class_id'] == 287, False) for e in found}  # 287: "Bruit aéronef"
    return sorted((e for e in events.values() if start <= e.peak < start + DAY_S), key=lambda e: e.peak)


def cdg(day):
    """A folder runs from 22:00 to 22:00 local: two of them for a day of UTC."""
    start, places, found, hours = begin(day), {}, collections.defaultdict(list), collections.defaultdict(set)
    for d in (day, next_day(day)):
        folder = f'{ROOT}bruitparif-events/raw/{d}/'
        places.update({s['site_name']: s for s in json.load(open(folder + 'sites.json'))['opendata']['site']})
        for f in glob.glob(folder + '*-events.json'):
            found[os.path.basename(f)[:-12]] += json.load(open(f))['opendata'].get('noise_event', [])
        for f in glob.glob(folder + '*-laeq.json'):
            for h in json.load(open(f))['opendata'].get('laeq_t', []):
                if h['weight'] >= 0.95 and 0 <= at(h['ts']) - start < DAY_S:
                    hours[os.path.basename(f)[:-10]].add(int(at(h['ts']) - start) // 3600)
    return {'B' + n[:5]: Station(places[n]['latitude'], places[n]['longitude'], hours[n], 62, 0, bruitparif(found[n], start))
            for n in sorted(hours)}


def ory(day):
    """The hours measured were not asked for: an hour with an event is taken as measured."""
    out = {}
    for name, (_, lat, lon) in ORLY.items():
        events = bruitparif(json.load(open(f'{ROOT}orly/raw/{day}-{name}.json'))['opendata']['noise_event'], begin(day))
        out[name] = Station(lat, lon, {int(e.peak - begin(day)) // 3600 for e in events}, 62, 0, events)
    return out


# ------------------------------------------------------------------------- Minneapolis-Saint Paul: macnoms.com
# The level of each second, for the loud stretches only: those that stay at 65 dB or more for 8 s, as their levels show.

def msp(day):
    levels, hours = collections.defaultdict(dict), set()
    for h in range(24):
        answer = json.load(open(f'{ROOT}minneapolis-msp/raw/noise-{day}T{h:02d}Z.json'))
        if answer:
            hours.add(h)
        for monitor, seconds in answer.items():
            levels[monitor].update({int(t): v for t, v in seconds.items()})
    out = {}
    for f in json.load(open(ROOT + 'minneapolis-msp/raw/monitors.json'))['features']:
        n = f['properties']['rmt_id']
        # Station 28 was set aside before the calibration (docs/METHOD.md, section 11).
        if f['properties']['end_time'] is None and n in levels and n != '28':
            lon, lat = f['geometry']['coordinates']
            out['M%02d' % int(n)] = Station(lat, lon, hours, 65, 8, stretches(levels[n], begin(day)))
    return out


def stretches(levels, start):
    out, run = [], []
    for t in sorted(levels) + [math.inf]:
        if run and t - run[-1] > 3:
            top, best, n = max(levels[x] for x in run), (0, 0), 0
            for x in run:  # the middle of the longest run of the loudest seconds
                n = n + 1 if levels[x] == top and levels.get(x - 1) == top else int(levels[x] == top)
                best = max(best, (n, -x))
            peak = -best[1] - (best[0] - 1) / 2
            if start <= peak < start + DAY_S:
                out.append(Event(run[0], peak, run[-1] + 1, top, db(sum(10 ** (levels[x] / 10) for x in run)), None, False))
            run = []
        run.append(t)
    return out


# ----------------------------------------------------- the level of every second: Tokyo-Haneda (ntrack.mlit.go.jp) and Lisbon
# Data: Lisbon Finals (lisbonfinals.com), CC BY 4.0.

def listened(levels, start, lat, lon):
    """An event rises by 10 dB over the background, the level exceeded 80 % of the time within 150 s of its minute."""
    floor = []
    for middle in range(30, DAY_S, 60):
        a, b = max(0, middle - 150), min(DAY_S, middle + 150)
        around = sorted(x for x in levels[a:b] if x is not None)
        floor.append(around[len(around) // 5] + 10 if len(around) >= 0.95 * (b - a) else None)
    taken, events = [False] * DAY_S, []
    loud = [i for i, x in enumerate(levels) if x is not None and floor[i // 60] is not None and x >= floor[i // 60]]
    for i in sorted(loud, key=lambda i: (-levels[i], i)):
        if taken[i]:
            continue
        inside = lambda k: 0 <= k < DAY_S and levels[k] is not None and levels[k] >= levels[i] - 10 and not taken[k]
        a = b = i
        while inside(a - 1):
            a -= 1
        while inside(b + 1):
            b += 1
        flank = a > 0 and taken[a - 1] or b + 1 < DAY_S and taken[b + 1]
        taken[a:b + 1] = [True] * (b + 1 - a)
        energy = db(sum(10 ** (x / 10) for x in levels[a:b + 1]))
        events.append(Event(start + a, start + i, start + b + 1, levels[i], energy, None, flank))
    hours = {h for h in range(24) if sum(x is not None for x in levels[h * 3600:(h + 1) * 3600]) >= 0.95 * 3600}
    return Station(lat, lon, hours, floor, 0, sorted(events, key=lambda e: e.peak))


def hnd(day):
    rows = lambda f: [x['attributes'] for x in json.load(gzip.open(f))['features']]
    folder, start, levels = f'{ROOT}tokyo-hnd/raw/{day}/', begin(day), collections.defaultdict(lambda: [None] * DAY_S)
    for f in glob.glob(folder + '*Z.json.gz'):
        for r in rows(f):
            second = r['noisedatetime'] // 1000 - start
            try:
                value = float(r['noisevalue'])
            except (TypeError, ValueError):
                continue
            if 0 <= second < DAY_S:
                levels[r['noisestationid']][second] = value
    return {s['stn_id']: listened(levels[s['stn_id']], start, s['twr_lat'], s['twr_lng'])
            for s in rows(folder + 'stations.json.gz') if s['stn_id'] in levels}


def lis_readings():
    if not hasattr(lis_readings, 'kept'):
        lis_readings.kept = collections.defaultdict(list)
        for f in glob.glob(ROOT + 'lisbon/raw/*.zip'):
            with zipfile.ZipFile(f) as z:
                for r in csv.DictReader(io.TextIOWrapper(z.open(z.namelist()[0]))):
                    if r['spl_db']:
                        lis_readings.kept[r['date']].append((float(r['timestamp']), float(r['spl_db'])))
    return lis_readings.kept


def lis(day):
    """A reading every 1.1 s: each second takes the nearest, within 1.2 s."""
    start, near = begin(day), [(9, None)] * DAY_S
    for t, v in lis_readings()[day]:
        for k in range(math.floor(t - start) - 1, math.floor(t - start) + 3):
            if 0 <= k < DAY_S and abs(start + k - t) <= 1.2:
                near[k] = min(near[k], (abs(start + k - t), v))
    return {'TERRACE': listened([v for _, v in near], start, 38.755039, -9.149986)}


# ------------------------------------------------------------------------------------ Chicago-O'Hare: the files of the airport
# The monitors in doubt are left out; their places, and why, are in docs/calibration.

DOUBT = {1, 10, 16, 19, 22, 24, 30}


@functools.cache
def chicago(text):
    return datetime.strptime(text, '%m/%d/%Y %H:%M').replace(tzinfo=ZoneInfo('America/Chicago')).timestamp()


def ord_events():
    if not hasattr(ord_events, 'kept'):
        ord_events.kept, seen = collections.defaultdict(list), set()
        for f in glob.glob(ROOT + 'chicago-ord/raw/ORD_[Ss]ingle_[Ee]vent_*.txt'):
            for r in list(csv.reader(open(f), delimiter='\t'))[1:]:
                if len(r) >= 7 and r[0].strip() and int(r[0]) not in DOUBT and tuple(r[:7]) not in seen:
                    seen.add(tuple(r[:7]))
                    t = chicago(r[2])
                    half = float(r[4]) / 2
                    ord_events.kept[int(r[0])].append(
                        Event(t - half, t, t + half, float(r[3]), float(r[6]), len(r) > 7 and r[7] == 'Aircraft', False))
    return ord_events.kept


def ord_(day):
    """The threshold is the quietest percent of the aircraft of the week around; an hour without any event is not measured."""
    start, out = begin(day), {}
    places = {int(r['monitor']): r for r in csv.DictReader(open(os.path.join(os.path.dirname(__file__), 'ord-monitors.csv')))}
    for n, events in sorted(ord_events().items()):
        week = sorted(e.level for e in events if start - 3 * DAY_S <= e.peak < start + 4 * DAY_S and e.aircraft)
        mine = sorted((e for e in events if start <= e.peak < start + DAY_S), key=lambda e: e.peak)
        if len(week) >= 100 and mine:
            out['O%02d' % n] = Station(float(places[n]['lat']), float(places[n]['lon']),
                                       {int(e.peak - start) // 3600 for e in mine}, week[len(week) // 100], 0, mine)
    return out


READERS = {'CDG': cdg, 'ORY': ory, 'MSP': msp, 'HND': hnd, 'LIS': lis, 'ORD': ord_}


def measured(airport):
    """The days of UTC whose measures are whole on the disk."""
    names = lambda pattern: {m[0] for f in glob.glob(ROOT + pattern) if (m := re.search(r'\d{4}-\d\d-\d\d', os.path.basename(f)))}
    if airport == 'CDG':
        days = {os.path.basename(os.path.dirname(f)) for f in glob.glob(ROOT + 'bruitparif-events/raw/*/manifest.json')}
        return {d for d in days if next_day(d) in days}
    if airport == 'ORY':
        return set.intersection(*(names(f'orly/raw/*-{s}.json') for s in ORLY))
    if airport == 'MSP':
        return set.intersection(*(names(f'minneapolis-msp/raw/noise-*T{h:02d}Z.json') for h in range(24)))
    if airport == 'HND':
        return {os.path.basename(d) for d in glob.glob(ROOT + 'tokyo-hnd/raw/2*') if len(glob.glob(d + '/*Z.json.gz')) == 144}
    if airport == 'LIS':
        return {d for d, v in lis_readings().items() if len(v) > 0.9 * DAY_S / 1.1}
    # The days of Chicago are local: the first and the last one are not whole.
    days = sorted({str(datetime.fromtimestamp(e.peak, timezone.utc).date()) for v in ord_events().values() for e in v})
    return {d for d in days if next_day(d) in days and next_day(d, -1) in days}


def reserved(airport):
    """The days kept for the exam of a new table: docs/calibration/trials/README.md says which."""
    name = {'CDG': 'Paris-CDG', 'MSP': 'Minneapolis', 'ORD': 'Chicago'}.get(airport)
    if name is None:
        return set()
    line = re.search(rf'^- {name}: (.*)[;.]$', open('docs/calibration/trials/README.md').read(), re.M)
    out, month = set(), None
    for word in line[1].replace(',', '').split():
        month, day = word.split('-') if '-' in word else (month, word)
        out.add(f'2026-{month}-{day}')
    return out


# ------------------------------------------------------------------------------------------------------------- reading the sites

def get(url, out, pause, keep=lambda raw: raw):
    if not os.path.exists(out):
        with urllib.request.urlopen(urllib.request.Request(url, headers={'User-Agent': 'Mozilla/5.0'}), timeout=120) as r:
            raw = r.read()
        json.loads(raw)
        with open(out + '.part', 'wb') as f:
            f.write(keep(raw))
        os.replace(out + '.part', out)
        time.sleep(pause)


def rumeur(what, **asked):
    return f'https://opendata.bruitparif.fr/data/rumeur/{what}/json?' + urllib.parse.urlencode(
        {**asked, 'lang': 'fr', 'host': 'survol.bruitparif.fr'})


def fetch(airport, day):
    if airport == 'MSP':
        for h in range(24):
            get(f'https://api.macnoms.com/api/ft/1/noise_data/{day}T{h:02d}:00:00.000Z/{day}T{h:02d}:59:59.000Z/',
                f'{ROOT}minneapolis-msp/raw/noise-{day}T{h:02d}Z.json', 1)
    elif airport == 'ORY':
        for name, (site, *_) in ORLY.items():
            get(rumeur('NoiseEvents2', site_id=site, from_ts=day + 'T00:00:00Z', to_ts=next_day(day) + 'T00:00:00Z',
                       max_noise_event_count=5000), f'{ROOT}orly/raw/{day}-{name}.json', 5)
    elif airport == 'CDG':
        for d in (day, next_day(day)):
            folder = f'{ROOT}bruitparif-events/raw/{d}/'
            if os.path.exists(folder + 'manifest.json'):
                continue
            os.makedirs(folder, exist_ok=True)
            get(rumeur('SiteList4'), folder + 'sites.json', 5)
            local = lambda x: datetime.fromisoformat(x + 'T22:00').replace(tzinfo=ZoneInfo('Europe/Paris')).astimezone(
                timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')
            span = {'from_ts': local(next_day(d, -1)), 'to_ts': local(d)}
            for s in json.load(open(folder + 'sites.json'))['opendata']['site']:
                if s.get('is_active') == 1 and 'aerial' in (s.get('tags') or '') and s.get('latitude') is not None \
                        and km(CENTRE['CDG'], (s['latitude'], s['longitude'])) <= 19.5:
                    get(rumeur('NoiseEvents2', site_id=s['site_id'], max_noise_event_count=5000, **span),
                        f"{folder}{s['site_name']}-events.json", 5)
                    get(rumeur('LAeq2NotInvalid', site_name=s['site_name'], sampling=3600, markers=1, **span),
                        f"{folder}{s['site_name']}-laeq.json", 5)
            json.dump({'date': d, 'span_utc': list(span.values())}, open(folder + 'manifest.json', 'w'))
    elif airport == 'HND':
        folder, first = f'{ROOT}tokyo-hnd/raw/{day}/', datetime.fromisoformat(day) + timedelta(hours=9)
        os.makedirs(folder, exist_ok=True)
        ask = lambda layer, **q: ('https://www.ntrack.mlit.go.jp/arcgis/rest/services/Ftanm_NoiseAnimeService/MapServer/'
                                  f'{layer}/query?' + urllib.parse.urlencode({'f': 'json', 'returnGeometry': 'false', **q}))
        get(ask(2, where=f"ddate = '{first:%Y/%m/%d}'", outFields='*', orderByFields='stn_id'), folder + 'stations.json.gz', 3,
            gzip.compress)
        for k in range(144):
            a = first + timedelta(minutes=10 * k)
            b = a + timedelta(seconds=599)
            get(ask(1, where=f"noisedatetime between '{a:%Y/%m/%d %H:%M:%S}' and '{b:%Y/%m/%d %H:%M:%S}'",
                    outFields='noisedatetime,noisestationid,noisevalue,noisecondition',
                    orderByFields='noisedatetime,noisestationid'),
                f'{folder}{a - timedelta(hours=9):%H%M}Z.json.gz', 3, gzip.compress)
    else:
        sys.exit(f'{airport}: its files are put by hand in {ROOT}, from the page of the network')


if __name__ == '__main__':
    airport, what, *rest = (sys.argv[1:] + ['days'])[:2] + sys.argv[3:]
    if airport not in READERS:
        sys.exit(f'no reader for {airport}; there is one for: {", ".join(READERS)}')
    if closed := reserved(airport) & set(rest):
        sys.exit(f'kept for an exam, not to be opened: {" ".join(sorted(closed))}')
    if what == 'fetch':
        for day in rest:
            fetch(airport, day)
            print(day, sum(len(s.events) for s in READERS[airport](day).values()), 'events')
    elif what == 'points':
        if len(rest) < 2:
            sys.exit('points FILE DAY...: the days to compare')
        with open(rest[0], 'w') as f:
            f.write('name,lat,lon\n')
            places = {n: (s.lat, s.lon) for day in rest[1:] for n, s in READERS[airport](day).items()}
            f.writelines(f'{n},{lat},{lon}\n' for n, (lat, lon) in sorted(places.items()))
        print(len(places), 'stations; --radius', math.ceil(max(km(CENTRE[airport], p) for p in places.values())) + 2)
    else:
        ready = measured(airport)
        flown = {os.path.basename(os.path.dirname(f)) for f in glob.glob('data/adsb.lol/*/SHA256SUMS')}
        for title, days in (('ready', {d for d in ready if d in flown and next_day(d) in flown}),
                            ('positions to download, of the day or of the next', {d for d in ready if not {d, next_day(d)} <= flown}),
                            ('positions without measures', flown - ready)):
            print(f'{title}:', *sorted(days - reserved(airport)))
        print('kept for an exam, not to be opened:', *sorted(reserved(airport)))
