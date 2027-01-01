"""The passes the program computed at noise stations, matched one by one with what these stations heard (the skill check-levels).

  compare.py AIRPORT PASSES.csv...    the files written by `--points`, with the official tables

The calibrated levels are the official ones with a value added by aircraft and phase, so that one run gives both.
The rules are those of the calibration (docs/calibration): they start from the passes, and no measure chooses a pass.

1. A pass is expected at its instant, with the travel of the sound and the lateness of the clock of the station.
2. It is kept when it is alone: no other within some 30 s, but those 10 dB quieter in the model. It is within 3 km, in an hour the
   station measured, not at the ends of the day.
3. Its event is the one whose peak is the nearest to the expected instant, a few seconds at most; one event for one pass.
4. Without an event, it was under the threshold of the station: it is counted as not recorded, or as masked if another sound was there.
5. Only the groups (aircraft, phase, band of distance) of 20 passes or more, recorded at 80 % or more, serve: elsewhere the
   threshold hides the quiet ones, and the gap would be false. The passes they miss take the mean of the gaps above their least one."""
import bisect, collections, csv, math, os, random, re, statistics, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stations as net

FAR_M, EDGE_S, QUIETER_DB, MASKED_S, DOWN = 3000, 300, 10, 20, 5
BANDS_M = (300, 500, 800, 1200, 1800, 2500, 3000)
median = statistics.median


def read_passes(files):
    """The passes by day and station, and the days the runs asked for, which the names of the files tell: a flight may begin before."""
    out, days = collections.defaultdict(list), set()
    for f in files:
        if '-calibrated-' in os.path.basename(f):
            sys.exit(f'{f}: calibrated already; give the passes of the official tables')
        first, last = re.search(r'(\d{4}-\d\d-\d\d)T00-(\d{4}-\d\d-\d\d)T23', os.path.basename(f)).groups()
        while first <= last:
            if first in days:
                sys.exit(f'{first} is in two of these files: each pass would count twice')
            days.add(first)
            first = net.next_day(first)
        for n, r in enumerate(csv.DictReader(open(f))):
            out[r['utc'][:10], r['point']].append({
                'id': (f, n), 'level': float(r['lamax_db']), 'sel': float(r['sel_db']), 'distance': float(r['distance_m']),
                'at': net.at(r['utc']) + float(r['distance_m']) / 340, 'aircraft': r['proxy'], 'phase': r['phase'],
                'day': r['utc'][:10], 'station': r['point']})
    if not out:
        sys.exit('no pass in these files')
    return out, sorted(days)


def share(p, before, after):
    """The part of the energy of a straight pass, in dB, that an event holds from `before` seconds before its peak to `after`."""
    t = 10 ** ((p['sel'] - p['level']) / 10)
    return net.db((math.atan(math.pi * after / t) + math.atan(math.pi * before / t)) / math.pi)


def match(passes, station, start, rule, late):
    """The passes of a station on a day, each with its `status`."""
    rows = sorted(({**p, 'expected': p['at'] + late, 'status': None} for p in passes), key=lambda r: (r['expected'], r['id']))
    times, events = [r['expected'] for r in rows], station.events
    peaks, longest = [e.peak for e in events], max((e.end - e.start for e in events), default=0)
    starts = sorted(range(len(events)), key=lambda k: events[k].start)
    begins = [events[k].start for k in starts]

    def others(row, first, last):
        near = rows[bisect.bisect_left(times, first):bisect.bisect_right(times, last)]
        return any(q is not row and q['level'] > row['level'] - QUIETER_DB for q in near)

    def threshold(row):
        t = station.threshold
        if isinstance(t, list):
            t = t[min(1439, max(0, int(row['expected'] - start) // 60))]
        if t is not None and station.held:  # the peak a straight pass needs to stay there long enough
            t += net.db(1 + (math.pi * station.held / 2 / 10 ** ((row['sel'] - row['level']) / 10)) ** 2)
        return t

    wanted = collections.defaultdict(list)
    for row in rows:
        t = row['expected']
        if not EDGE_S <= t - start < net.DAY_S - EDGE_S:
            row['status'] = 'edge of the day'
        elif row['distance'] > FAR_M:
            row['status'] = 'far'
        elif int(t - start) // 3600 not in station.hours:
            row['status'] = 'hour not measured'
        elif others(row, t - rule.alone, t + rule.alone):
            row['status'] = 'not alone'
        else:
            found = range(bisect.bisect_left(peaks, t - rule.before), bisect.bisect_right(peaks, t + rule.after))
            near = [k for k in found if events[k].aircraft is not False and not events[k].flank]
            if rule.minute and (len(found) > 1 or len(near) < len(found)):
                row['status'] = 'masked'
            elif near:
                k = min(near, key=lambda k: (abs(peaks[k] - t), k))
                wanted[k].append(row)
    for k, rivals in wanted.items():
        e = events[k]
        row = min(rivals, key=lambda r: abs(e.peak - r['expected']))
        row.update(status='matched', gap=row['level'] - e.level, late=e.peak - row['expected'], measured=e.level)
        longer = (e.end - e.start) / (6 / math.pi * 10 ** ((row['sel'] - row['level']) / 10))
        if rule.shape and not 1 / rule.shape <= longer <= rule.shape:
            row['status'] = 'another shape'
        if rule.minute or not others(row, e.start, e.end):  # else the event holds the energy of another aircraft too
            row['energy'] = row['sel'] + share(row, e.peak - e.start, e.end - e.peak) - e.energy
    for row in rows:
        if row['status'] not in (None, 'matched'):
            continue
        least, t = threshold(row), row['expected']
        around = starts[bisect.bisect_left(begins, t - longest):bisect.bisect_right(begins, t)]
        if least is None:
            row['status'] = 'threshold not known'
        elif row['status'] is None and (any(events[k].end >= t for k in around)
                                        or bisect.bisect_left(peaks, t - MASKED_S) < bisect.bisect_right(peaks, t + MASKED_S)):
            row['status'] = 'masked'
        elif row['status'] is None or row['measured'] < least:
            row.update(status='not recorded', least=row['level'] - least)
            row.pop('gap', None), row.pop('energy', None)
    # A station that misses many passes in a row the model puts over its threshold, without any event between, was down.
    silent = []
    for row in rows + [None]:
        if row and row['status'] not in ('matched', 'not recorded', 'masked', 'another shape'):
            continue
        quiet = row and row['status'] == 'not recorded' and 'measured' not in row
        if not quiet or silent and bisect.bisect_left(peaks, silent[0]['expected']) != bisect.bisect_left(peaks, row['expected']):
            if sum(r['least'] >= 0 for r in silent) >= DOWN:
                for r in silent:
                    r['status'] = 'station down'
            silent = []
        if quiet:
            silent.append(row)
    return rows


def clocks(airport, passes, heard):
    """How late each station is on each day: over the day, else over all its days, else over the network, 20 near passes at least."""
    rule, late = net.RULES[airport], collections.defaultdict(list)
    if rule.minute:
        return lambda day, station: 0.0
    for (day, name), station in heard.items():
        for r in match(passes[day, name], station, net.begin(day), rule._replace(before=20, after=20, shape=None), 0.0):
            if r['status'] == 'matched' and r['distance'] <= 1500:
                for key in ((day, name), name, None):
                    late[key].append(r['late'])
    return lambda day, station: next((median(late[k]) for k in ((day, station), station, None) if len(late[k]) >= 20), 0.0)


def well_recorded(rows):
    groups, out = collections.defaultdict(list), []
    for r in rows:
        if r['status'] in ('matched', 'not recorded'):
            groups[r['aircraft'], r['phase'], next(b for b in BANDS_M if r['distance'] <= b)].append(r)
    for group in groups.values():
        gaps = [r['gap'] for r in group if r['status'] == 'matched']
        if len(group) >= 20 and len(gaps) >= 0.8 * len(group):
            for r in group:
                if r['status'] == 'not recorded':
                    r = {**r, 'gap': statistics.fmean([g for g in gaps if g > r['least']] or [r['least']])}
                out.append(r)
    return out


def interval(rows):
    """The 95 % interval of the median of the energy, whole days drawn again: the passes of a day are not independent."""
    days = collections.defaultdict(list)
    for r in rows:
        days[r['day']].append(r['energy'])
    if len(days) < 3:
        return ''
    draw = random.Random(1)
    found = sorted(median([x for d in draw.choices(list(days), k=len(days)) for x in days[d]]) for _ in range(300))
    return f'[{found[7]:+.1f}, {found[292]:+.1f}]'


def told(name, rows, added):
    energy = [r for r in rows if 'energy' in r]
    if len(energy) < 10:
        return
    q = statistics.quantiles([r['energy'] for r in energy], n=4)
    more = lambda r: added.get((r['aircraft'], r['phase']), 0.0)
    print(f"{name:32}{len(rows):6}{median(r['distance'] for r in rows):7.0f} m{median(r['gap'] for r in rows):+8.1f}"
          f"{q[1]:+8.1f}{q[2] - q[0]:7.1f}{median(r['gap'] + more(r) for r in rows):+9.1f}"
          f"{median(r['energy'] + more(r) for r in energy):+8.1f}  {interval(energy)}")


def main(airport, files):
    passes, days = read_passes(files)
    if closed := net.reserved(airport) & set(days):
        sys.exit(f'kept for an exam, not to be opened: {" ".join(sorted(closed))}')
    heard = {(day, name): s for day in days for name, s in net.READERS[airport](day).items()}
    clock, rule = clocks(airport, passes, heard), net.RULES[airport]
    run = lambda shift: [r for (day, name), s in heard.items()
                         for r in match(passes[day, name], s, net.begin(day), rule, clock(day, name) + shift)]
    rows = run(0)
    count = collections.Counter(r['status'] for r in rows)
    print(f'{airport}, {len(days)} days: {" ".join(days)}\n{len(rows)} passes:', ', '.join(f'{k} {n}' for k, n in count.most_common()))
    by_chance = collections.Counter(r['status'] for r in run(420))
    of = lambda c: 100 * c['matched'] / max(1, c['matched'] + c['not recorded'] + c['masked'] + c['another shape'])
    print(f'matched: {of(count):.0f} % of the passes kept; with the clock moved by 7 min, so by chance: {of(by_chance):.0f} %')
    lone = sum(len([e for e in s.events if e.aircraft is not False]) for s in heard.values()) - count['matched']
    print(f'events of the stations without a pass kept: {lone}\n')
    added = {}
    for r in csv.DictReader(open('reference/noise-calibration/calibration.csv')):
        for phase in ('departure', 'approach'):
            added[r['aircraft'], phase] = float(r[phase + '_db'])
    good = well_recorded(rows)
    print(f"{'model less measure, median, dB':32}passes distance    peak  energy spread | calibrated, peak energy  [95 % of the energy]")
    for phase in ('approach', 'departure'):
        mine = [r for r in good if r['phase'] == phase]
        told(phase.upper(), mine, added)
        for what, key in (('station', lambda r: r['station']), ('aircraft', lambda r: r['aircraft']),
                          ('up to, m', lambda r: next(b for b in BANDS_M if r['distance'] <= b))):
            groups = collections.defaultdict(list)
            for r in mine:
                groups[key(r)].append(r)
            order = sorted(groups) if what == 'up to, m' else sorted(groups, key=lambda k: -len(groups[k]))
            for k in order[:12]:
                told(f'  {what} {k}', groups[k], added)


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2:])
