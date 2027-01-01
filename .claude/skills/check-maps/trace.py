"""What an aircraft really sent around an instant, from the archives of `data/adsb.lol`.

usage: python3 -I trace.py DAY,ADDRESS,HH:MM:SS... (times in UTC; ask for all those of a day at once: the archive is read whole)
"""

import glob
import gzip
import json
import sys
import tarfile

AROUND = 60  # The seconds told before and after.
MOST = 40  # The most points told.


class Joined:
    """The parts of an archive, read as one file."""

    def __init__(self, paths):
        self.files = [open(path, "rb") for path in paths]

    def read(self, size):
        text = b""
        while len(text) < size and self.files:
            more = self.files[0].read(size - len(text))
            text += more
            if not more:
                self.files.pop(0)
        return text


wanted = {}
for one in sys.argv[1:]:
    day, address, time = one.split(",")
    wanted.setdefault(day, {}).setdefault(address.lower(), []).append(time)


def tell(day, address, trace, times):
    midnight = trace["timestamp"] % 86_400
    print(f"\n== {day} {address} {trace.get('r', '?')} {trace.get('t', '?')} {trace.get('desc', '')}")
    points = [(midnight + point[0], point) for point in trace["trace"]]
    for time in times:
        hours, minutes, seconds = map(int, time.split(":"))
        at = hours * 3600 + minutes * 60 + seconds
        near = [i for i, (when, _) in enumerate(points) if abs(when - at) <= AROUND]
        print(f"-- {time}: {len(near)} points; seconds, place, altitude in ft, speed in kt, track, geometric altitude, source")
        if not near:
            continue
        # With those next to them, however far.
        shown = points[max(0, near[0] - 2) : near[-1] + 3]
        for when, p in shown[:: max(1, len(shown) // MOST)]:
            more = p[8] or {}
            said = " ".join(more.get(key, "") for key in ("flight", "category"))
            print(f"{when - at:+8.0f}  {p[1]:.4f},{p[2]:.4f}  {p[3]}  {p[4]}  {p[5]}  {p[10]}  {p[9]}  {said}")


for day, by_address in wanted.items():
    parts = sorted(glob.glob(f"data/adsb.lol/{day}/*.tar*"))
    if not parts:
        sys.exit(f"no archive of {day} in data/adsb.lol")
    archive = tarfile.open(fileobj=Joined(parts), mode="r|")
    for member in archive:
        address = member.name.rsplit("trace_full_", 1)[-1].removesuffix(".json")
        if address in by_address:
            text = archive.extractfile(member).read()
            plain = gzip.decompress(text) if text.startswith(b"\x1f\x8b") else text
            tell(day, address, json.loads(plain), by_address.pop(address))
            if not by_address:
                break
    for address in by_address:
        print(f"\n== {day} {address}: no trace")
