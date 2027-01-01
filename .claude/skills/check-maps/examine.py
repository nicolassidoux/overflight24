"""Looks for what is strange on a map, or for what changed between two.

usage: python3 examine.py PAGE.html OUT [OLD.html]
Run from the repository. Prints the figures and the peaks, isolated ones first, as a table that `overflight --points` reads: OUT.csv. Draws OUT.png.
With OLD.html, a page of the same place and cells, tells and draws what changed since. The levels are those of the first noise
tables of the page.
"""

import base64
import csv
import json
import sys
import zlib

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
import pyproj

BLOCK = 1_000  # A peak is looked for by blocks of this side, in metres.
AROUND = 4  # It is the highest of the blocks up to this many away.
ISOLATED = 9  # Over the median of these blocks, in dB: a peak to explain.
FAINT = 34  # The LAeq under which a peak does not matter, in dB(A).


def load(path):
    text = open(path).read()
    view, _ = json.JSONDecoder().raw_decode(text[text.index("const VIEW = ") + 13 :])
    grid, levels = view["grid"], len(view["levels"])
    shape = grid["rows"], grid["columns"]
    cells = shape[0] * shape[1]
    maps = []
    for one in view["maps"]:
        plain = zlib.decompress(base64.b64decode(one["data"] if isinstance(one["data"], str) else one["data"][0]))
        # The Lden, the Lnight in the pages since the end of 2026, and the LAeq; then the passes.
        kinds = (len(plain) // cells - 4 * levels) // 2
        tenths = np.frombuffer(plain, "<i2", kinds * cells).reshape(kinds, *shape)
        passes = np.frombuffer(plain, "<u4", levels * cells, 2 * kinds * cells).reshape(levels, *shape)
        maps.append((one["name"], one["hours"], np.where(tenths == -32768, np.nan, tenths / 10)[[0, -1]], passes))
    return view, maps


def areas(lden, cell):
    return ", ".join(f">={level} dB {(lden >= level).sum() * cell:.1f} km2" for level in (45, 55, 65))


page, out = sys.argv[1:3]
view, maps = load(page)
grid, plane, side = view["grid"], view["plane"], view["grid"]["side"]
utm = pyproj.Proj(proj="tmerc", lat_0=0, lon_0=plane["meridian"], k=0.9996, x_0=500_000, y_0=plane["north"], ellps="WGS84")
km2 = side * side / 1e6
half = grid["columns"] * side / 2_000
extent = [-half, half, -half, half]


def place(row, column):
    lon, lat = utm(grid["east"] + (column + 0.5) * side, grid["north"] + (row + 0.5) * side, inverse=True)
    return lat, lon


with open("data/index/airports.csv") as table:
    sites = [row for row in csv.DictReader(table) if row["type"] not in ("closed", "balloonport")]
sites_at = np.radians([[float(site["latitude_deg"]), float(site["longitude_deg"])] for site in sites])


def nearest(lat, lon):
    """The nearest airfield or heliport, and how far, in kilometres."""
    lat, lon = np.radians([lat, lon])
    apart = 6_371 * np.hypot(sites_at[:, 0] - lat, (sites_at[:, 1] - lon) * np.cos(lat))
    i = apart.argmin()
    return f"{apart[i]:.1f} km from {sites[i]['ident']} {sites[i]['name'][:30]} ({sites[i]['type']})"


for name, hours, (lden, laeq), passes in maps:
    spread = np.nanpercentile(laeq, [1, 50, 99])
    print(f"{name}: {hours} h; Lden {areas(lden, km2)}; highest {np.nanmax(lden):.1f}; LAeq 1/50/99 % {spread.round(1)}")
print(f"hours of the flows shown: {sum(one[1] for one in maps[1:])} of {maps[0][1]}")

(lden, laeq), passes = maps[0][2:]
filled = np.nan_to_num(laeq, nan=-99)
k = max(1, round(BLOCK / side))
rows, columns = (n // k for n in filled.shape)
blocks = filled[: rows * k, : columns * k].reshape(rows, k, columns, k).max((1, 3))
peaks = []
for row in range(AROUND, rows - AROUND):
    for column in range(AROUND, columns - AROUND):
        level = blocks[row, column]
        near = blocks[row - AROUND : row + AROUND + 1, column - AROUND : column + AROUND + 1]
        if level < FAINT or near.max() > level:
            continue
        cells = filled[row * k : (row + 1) * k, column * k : (column + 1) * k]
        r, c = np.unravel_index(cells.argmax(), cells.shape)
        peaks.append((level - np.median(near), row * k + r, column * k + c))
peaks.sort(reverse=True)
print("\npeaks: over the blocks around, LAeq, km east and north of the centre, passes by level")
with open(out + ".csv", "w") as table:
    table.write("name,lat,lon\n")
    for i, (over, r, c) in enumerate(peaks[:40]):
        lat, lon = place(r, c)
        table.write(f"p{i:02d},{lat:.6f},{lon:.6f}\n")
        mark = "ISOLATED" if over >= ISOLATED else ""
        east, north = c * side / 1000 - half, r * side / 1000 - half
        print(f"p{i:02d} +{over:4.1f} {laeq[r, c]:5.1f} {east:6.1f} {north:6.1f}  {lat:.4f},{lon:.4f} {passes[:, r, c].tolist()} {nearest(lat, lon)} {mark}")

steps = [np.nan_to_num(np.abs(np.diff(laeq, axis=axis))) for axis in (0, 1)]
for name, step in zip(("north", "east"), steps):
    r, c = np.unravel_index(step.argmax(), step.shape)
    print(f"step to the next cell {name}: worst {step.max():.1f} dB at {place(r, c)[0]:.4f},{place(r, c)[1]:.4f}; over 4 dB, {(step > 4).sum()}")

daily = [np.log10(np.maximum(passes[i] * 24 / maps[0][1], 0.03)) for i in (0, -1)]
drawn = [
    (laeq, "LAeq", 15, 65, "turbo"),
    (lden - laeq, "Lden - LAeq: 0 by day, 10 by night", 0, 10, "viridis"),
    (daily[0], f"passes a day over {view['levels'][0]} dB, log10", -1.5, 2.7, "turbo"),
    (daily[1], f"passes a day over {view['levels'][-1]} dB, log10", -1.5, 2.5, "turbo"),
]
if len(sys.argv) > 3:
    old_view, old_maps = load(sys.argv[3])
    if old_view["grid"] != grid:
        sys.exit("the two pages do not have the same cells")
    old, old_laeq = old_maps[0][2]
    change = lden - old
    loud = change[old >= 45]
    print(f"\nbefore: Lden {areas(old, km2)}; highest {np.nanmax(old):.1f}")
    print(f"change of the Lden: lower by over 1 dB on {(change < -1).sum() * km2:.1f} km2, by over 3 on {(change < -3).sum() * km2:.1f}; "
          f"higher by over 1 on {(change > 1).sum() * km2:.1f}; median over 45 dB {np.median(loud):.2f}")
    for word, sign in (("lower", -1), ("higher", 1)):
        left = np.nan_to_num(sign * change)
        for _ in range(8):
            r, c = np.unravel_index(left.argmax(), left.shape)
            if left[r, c] <= 1:
                break
            print(f"  {word} by {left[r, c]:.1f} dB at {place(r, c)[0]:.4f},{place(r, c)[1]:.4f}: {old[r, c]:.1f} -> {lden[r, c]:.1f}")
            width = round(2_500 / side)
            left[max(0, r - width) : r + width + 1, max(0, c - width) : c + width + 1] = 0
    drawn[1] = (change, "change of the Lden", -10, 10, "RdBu_r")
figure, axes = plt.subplots(2, 2, figsize=(15, 14))
for axis, (values, title, low, high, colours) in zip(axes.flat, drawn):
    image = axis.imshow(np.where(np.isnan(lden), np.nan, values), origin="lower", extent=extent, vmin=low, vmax=high,
                        cmap=colours, interpolation="nearest")
    axis.set_title(title)
    figure.colorbar(image, ax=axis, shrink=0.7)
figure.tight_layout()
figure.savefig(out + ".png", dpi=75)
