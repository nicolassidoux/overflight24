// The page: draws the cells of the map and of the metric chosen, their contours and their legend, over the tiles of a
// server of OpenStreetMap, and gives every value of a cell on a click. It reads VIEW, written by the program, and
// fetches nothing but the tiles.
"use strict";
(function () {
  const OPACITY = 0.65;
  // A level of the values outside the map, or not known, in tenths of dB.
  const OUTSIDE = -32768;
  // The metrics, in the order of their menu; the passes follow, by level.
  const LDEN = 0, LNIGHT = 1, LAEQ = 2, PASSES = 3;

  // Grey under 30 dB(A), where no pass is counted; then the darker, the louder, whatever the hue.
  const LEVEL_COLOURS = [
    [0, "#bdbdbd"], [29.9, "#bdbdbd"], [30, "#b7e1a1"], [37.5, "#f0c04a"], [41.5, "#ee8a3a"], [45, "#e8433a"],
    [50, "#c01f45"], [55, "#951761"], [60, "#6c1b78"], [65, "#481a73"], [70, "#2b1259"],
  ];
  // Other hues for the passes a day, so that the two do not read alike (ColorBrewer YlGnBu).
  const PASS_COLOURS = [
    [0, "#ffffcc"], [1, "#c7e9b4"], [5, "#7fcdbb"], [20, "#41b6c4"], [50, "#1d91c0"], [100, "#225ea8"], [200, "#0c2c84"],
  ];
  const NO_PASS = "#bdbdbd";
  // The reception, in the order of `src/reception.rs`: its name, its colour (from blue to orange, for the colour-blind too),
  // and whether it is hatched over the levels, which may be too low there.
  const UNKNOWN = 0;
  const RECEPTION = [
    ["not known: too few aircraft low enough to tell", "#ffffff", true],
    ["good, down to near the ground", "#4a90c2", false],
    ["fair: a part of the aircraft lost near the ground", "#cfe3f0", false],
    ["poor: half of the aircraft or more lost near the ground", "#f0a04b", true],
    ["poor even in altitude", "#8c3b0c", true],
  ];
  // The hatches: a line every so many pixels, this wide, in this grey, and its share over the levels.
  const HATCH = 8, HATCH_WIDTH = 1.5, HATCH_GREY = 70, HATCH_SHARE = 0.45;

  const OSM = '© <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors, tiles ';
  const SERVERS = [
    { name: "OSM France", url: "https://{s}.tile.openstreetmap.fr/osmfr/{z}/{x}/{y}.png",
      credit: OSM + '<a href="https://www.openstreetmap.fr">OSM France</a>' },
    { name: "OSM Germany", url: "https://tile.openstreetmap.de/{z}/{x}/{y}.png",
      credit: OSM + '<a href="https://www.openstreetmap.de">OSM Germany</a>' },
    { name: "OSM Switzerland", url: "https://tile.osm.ch/switzerland/{z}/{x}/{y}.png",
      credit: OSM + '<a href="https://osm.ch">OSM Switzerland</a>' },
  ];

  // The values of a map

  // Base64, then zlib.
  async function unpack(data) {
    const binary = atob(data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate"));
    return new Response(stream).arrayBuffer();
  }

  // Packed: the Lden, the Lnight and the LAeq in tenths of dB(A), then the passes at or above each level; the cells by
  // rows from the south-west.
  async function decode(data, shown) {
    const view = new DataView(await unpack(data));
    const cells = GRID.columns * GRID.rows;
    let at = 0;
    function plane(Values, size, read) {
      const values = new Values(cells);
      for (let i = 0; i < cells; i++, at += size) values[i] = read.call(view, at, true);
      return values;
    }
    const level = function () { return plane(Int16Array, 2, view.getInt16); };
    return {
      hours: shown.hours,
      nights: shown.nights,
      tenths: [level(), level(), level()],
      passes: VIEW.levels.map(function () { return plane(Uint32Array, 4, view.getUint32); }),
    };
  }

  // The value of a cell: dB(A), or passes a day; NaN outside the map, or if not known.
  function value(values, metric, cell) {
    if (values.tenths[metric < PASSES ? metric : LDEN][cell] === OUTSIDE) return NaN;
    if (metric < PASSES) return values.tenths[metric][cell] / 10;
    return (24 * values.passes[metric - PASSES][cell]) / values.hours;
  }

  // The plane of the map: the series of Krüger, as in `src/grid.rs`

  const GRID = VIEW.grid, UTM = VIEW.plane;

  function project(lat, lon) {
    const tan = Math.tan((lat * Math.PI) / 180);
    const lambda = (((((lon - UTM.meridian + 180) % 360) + 360) % 360) - 180) * Math.PI / 180;
    const sigma = Math.sinh(UTM.eccentricity * Math.atanh((UTM.eccentricity * tan) / Math.hypot(tan, 1)));
    const tau = tan * Math.hypot(sigma, 1) - sigma * Math.hypot(tan, 1);
    const xi = Math.atan2(tau, Math.cos(lambda));
    const eta = Math.asinh(Math.sin(lambda) / Math.hypot(tau, Math.cos(lambda)));
    let north = xi, east = eta;
    UTM.alpha.forEach(function (alpha, i) {
      const j = 2 * (i + 1);
      north += alpha * Math.sin(j * xi) * Math.cosh(j * eta);
      east += alpha * Math.cos(j * xi) * Math.sinh(j * eta);
    });
    return [500000 + UTM.radius * east, UTM.north + UTM.radius * north];
  }

  function unproject(east, north) {
    const DEGREE = 111132.95;
    let lat = (north - UTM.north) / DEGREE, lon = UTM.meridian;
    for (let i = 0; i < 40; i++) {
      const found = project(lat, lon);
      const de = east - found[0], dn = north - found[1];
      if (Math.hypot(de, dn) < 0.1) break;
      const turn = ((lon - UTM.meridian) * Math.PI / 180) * Math.sin(lat * Math.PI / 180);
      lat += (dn * Math.cos(turn) - de * Math.sin(turn)) / DEGREE;
      lon += (de * Math.cos(turn) + dn * Math.sin(turn)) / (DEGREE * Math.cos(lat * Math.PI / 180));
    }
    return [lat, lon];
  }

  // The cell that holds a point of the plane, or -1.
  function cellAt(east, north) {
    const column = Math.floor((east - GRID.east) / GRID.side), row = Math.floor((north - GRID.north) / GRID.side);
    if (column < 0 || column >= GRID.columns || row < 0 || row >= GRID.rows) return -1;
    return row * GRID.columns + column;
  }

  // The colours

  function rgb(hex) {
    return [1, 3, 5].map(function (at) { return parseInt(hex.slice(at, at + 2), 16); });
  }

  // The colour of a value, between the two nearest of a scale; beyond its ends, that of the end.
  function interpolate(scale, v) {
    let k = 0;
    while (k < scale.length - 2 && v > scale[k + 1][0]) k++;
    const a = scale[k], b = scale[k + 1];
    const f = Math.min(1, Math.max(0, (v - a[0]) / (b[0] - a[0])));
    const from = rgb(a[1]), to = rgb(b[1]);
    return from.map(function (c, i) { return c + f * (to[i] - c); });
  }

  // The colour of each cell, transparent outside the map.
  function colour(values, metric) {
    const cells = GRID.columns * GRID.rows;
    const out = new Uint8ClampedArray(4 * cells);
    const known = new Map();
    for (let i = 0; i < cells; i++) {
      const v = value(values, metric, i);
      if (Number.isNaN(v)) continue;
      let c = known.get(v);
      if (!c) {
        c = metric < PASSES ? interpolate(LEVEL_COLOURS, v) : v === 0 ? rgb(NO_PASS) : interpolate(PASS_COLOURS, v);
        known.set(v, c);
      }
      out.set(c, 4 * i);
      out[4 * i + 3] = 255;
    }
    return out;
  }

  // The colour of the reception of each cell of the map, which are those where a level is told.
  function receptionColour(values) {
    const out = new Uint8ClampedArray(4 * reception.length);
    const colours = RECEPTION.map(function (of) { return rgb(of[1]).concat(255); });
    reception.forEach(function (of, i) {
      if (values.tenths[LDEN][i] !== OUTSIDE) out.set(colours[of], 4 * i);
    });
    return out;
  }

  // The contours

  // The lines where the values, taken at the centres of the cells and linear in between, cross a threshold.
  function contour(values, metric, threshold) {
    const w = GRID.columns;
    const at = function (cell) { return value(values, metric, cell); };
    // A line crosses the sides of the squares of four centres: 2 k from the centre k to the next of its row, 2 k + 1 to
    // that of the next row. Each side crossed, with the sides it is joined to.
    const joined = new Map();
    function link(a, b) {
      [[a, b], [b, a]].forEach(function (pair) {
        if (!joined.has(pair[0])) joined.set(pair[0], []);
        joined.get(pair[0]).push(pair[1]);
      });
    }
    for (let row = 0; row + 1 < GRID.rows; row++) {
      for (let column = 0; column + 1 < w; column++) {
        const k = row * w + column;
        // Around the square, with the side that follows each corner.
        const corners = [at(k), at(k + 1), at(k + 1 + w), at(k + w)];
        const sides = [2 * k, 2 * (k + 1) + 1, 2 * (k + w), 2 * k + 1];
        if (corners.some(Number.isNaN)) continue;
        const above = corners.map(function (v) { return v >= threshold; });
        const crossed = [0, 1, 2, 3].filter(function (i) { return above[i] !== above[(i + 1) % 4]; });
        if (crossed.length === 2) link(sides[crossed[0]], sides[crossed[1]]);
        if (crossed.length === 4) {
          // Two opposite corners are above: the mean tells whether they are joined.
          const middle = (corners[0] + corners[1] + corners[2] + corners[3]) / 4 >= threshold;
          const first = above[0] === middle ? 0 : 3;
          link(sides[first], sides[(first + 1) % 4]);
          link(sides[(first + 2) % 4], sides[(first + 3) % 4]);
        }
      }
    }
    function point(side) {
      const k = side >> 1, down = side & 1;
      const from = at(k), to = at(down ? k + w : k + 1);
      const t = (threshold - from) / (to - from);
      const column = (k % w) + 0.5 + (down ? 0 : t), row = Math.floor(k / w) + 0.5 + (down ? t : 0);
      return unproject(GRID.east + column * GRID.side, GRID.north + row * GRID.side);
    }
    const lines = [], done = new Set();
    function follow(start) {
      if (done.has(start)) return;
      const line = [];
      let side = start, last = start;
      while (side !== undefined) {
        done.add(side);
        line.push(point(side));
        last = side;
        side = joined.get(side).find(function (next) { return !done.has(next); });
      }
      if (line.length > 2 && joined.get(last).includes(start)) line.push(line[0]);
      lines.push(line);
    }
    // The open lines from their ends first, then the closed ones.
    joined.forEach(function (to, side) { if (to.length === 1) follow(side); });
    joined.forEach(function (to, side) { follow(side); });
    return lines;
  }

  function thresholds(metric) {
    return metric === LAEQ ? [] : [VIEW.contours.lden, VIEW.contours.lnight][metric] || VIEW.contours.passes;
  }

  function lineStyle(metric, threshold) {
    const solid = { color: "#000000", opacity: 0.9, weight: 2 };
    const dashed = Object.assign({ dashArray: "6 5" }, solid);
    if (metric < PASSES) return threshold === thresholds(metric)[1] ? solid : dashed;
    if (threshold >= 100) return Object.assign({}, solid, { weight: 3.5 });
    if (threshold >= 50) return solid;
    if (threshold >= 20) return dashed;
    return Object.assign({}, solid, { weight: 1.5, dashArray: "1 4", lineCap: "round" });
  }

  // The legend

  function sample(style) {
    return '<svg class="line" width="28" height="8"><line x1="1" y1="4" x2="27" y2="4" stroke="' + style.color +
      '" stroke-width="' + style.weight + '" stroke-dasharray="' + (style.dashArray || "none") +
      '" stroke-linecap="' + (style.lineCap || "butt") + '"/></svg>';
  }

  // A scale of colours, each at its place from 0 to 1, and the numbers under it.
  function bar(colours, marks) {
    const percent = function (place) { return (100 * place).toFixed(1) + "%"; };
    return '<div class="scale" style="background: linear-gradient(to right, ' +
      colours.map(function (c) { return c[1] + " " + percent(c[0]); }).join(", ") + ')"></div><div class="marks">' +
      marks.map(function (m) { return '<span style="left: ' + percent(m[0]) + '">' + m[1] + "</span>"; }).join("") + "</div>";
  }

  // What the levels follow: Doc 29 at best, and only by the official noise tables and fully computed.
  function followed(tables) {
    const why = [];
    if (tables !== "Official") why.push("noise tables corrected by the measures of noise stations");
    if (VIEW.fast) why.push("fast, approximate computation");
    return '<div class="unit"><b>' + (why.length ? "Outside ECAC Doc 29</b>: " + why.join("; ") :
      "Method of ECAC Doc 29</b>, on observed tracks") + ' (<a href="#" class="levels">more</a>)</div>';
  }

  const HATCHED = '<span class="below hatched"></span> ';

  function receptionLegend() {
    // From the best to the worst, then the unknown.
    document.getElementById("legend").innerHTML = "<b>Reception of the aircraft</b>, over the whole period" +
      [1, 2, 3, 4, 0].map(function (of) {
        const box = of === UNKNOWN ? HATCHED : '<span class="below" style="background: ' + RECEPTION[of][1] + '"></span> ';
        return '<div class="unit">' + box + RECEPTION[of][0] + "</div>";
      }).join("");
  }

  // Told on the maps of the noise: what the hatches are, and first the reception at the place asked for, if it is one of them.
  function warning() {
    const here = reception[cellAt(GRID.centre[0], GRID.centre[1])];
    const isHatched = function (of, i) { return RECEPTION[of][2] && values.tenths[LDEN][i] !== OUTSIDE; };
    if (!reception.some(isHatched)) return "";
    const told = here === UNKNOWN ? "Reception not known at the centre of the map: levels may be too low there" :
      "Poor reception at the centre of the map: levels too low there";
    return (RECEPTION[here][2] ? '<div class="unit warning">' + told + "</div>" : "") + '<div class="unit">' + HATCHED + "reception poor or not known: levels may be too low</div>";
  }

  function legend(metric, tables, nights) {
    const box = function (colour) { return '<span class="below" style="background: ' + colour + '"></span> '; };
    let html;
    if (metric < PASSES) {
      const place = function (level) { return (level - 30) / 40; };
      const loud = LEVEL_COLOURS.filter(function (c) { return c[0] >= 30; });
      html = bar(loud.map(function (c) { return [place(c[0]), c[1]]; }),
        [30, 40, 45, 50, 55, 60, 70].map(function (level) { return [place(level), level]; }));
      html += '<div class="unit">' + box(LEVEL_COLOURS[0][1]) + "&lt; 30 dB(A)</div>";
    } else {
      // Evenly spaced: the scale is read as steps, not as a line of numbers.
      const last = PASS_COLOURS.length - 1;
      html = bar(PASS_COLOURS.map(function (c, i) { return [i / last, c[1]]; }),
        PASS_COLOURS.map(function (c, i) { return [i / last, c[0] + (i === last ? "+" : "")]; }).slice(1));
      html += '<div class="unit">passes a day at or above ' + VIEW.levels[metric - PASSES] + " dB(A); " + box(NO_PASS) + "none</div>";
    }
    if (metric === LNIGHT && !nights) html += '<div class="unit">No hour of the night in this map</div>';
    thresholds(metric).slice().reverse().forEach(function (threshold) {
      const of = threshold === thresholds(metric)[1] ? "EU strategic noise maps (2002/49/EC)" : "WHO guideline (2018)";
      html += '<div class="unit">' + sample(lineStyle(metric, threshold)) + " " +
        (metric < PASSES ? threshold + " dB, " + of : threshold + " a day") + "</div>";
    });
    document.getElementById("legend").innerHTML = html + warning() + followed(tables);
  }

  // The base map

  const map = L.map("map");
  const corners = [[0, 0], [0, GRID.rows], [GRID.columns, 0], [GRID.columns, GRID.rows]];
  map.fitBounds(corners.map(function (c) { return unproject(GRID.east + c[0] * GRID.side, GRID.north + c[1] * GRID.side); }));
  map.attributionControl.setPrefix(false);
  map.attributionControl.addAttribution(
    "Data: adsb.lol, Copernicus, NOAA, OpenSky, EASA | " + '<a href="#" id="method">Method and limits</a>');
  const layers = SERVERS.map(function (server) {
    return L.tileLayer(server.url, { maxZoom: 19, attribution: server.credit });
  });
  const menu = {};
  SERVERS.forEach(function (server, i) { menu[server.name] = layers[i]; });
  // Its list always open: the icon of the folded menu is an image the page does not carry.
  L.control.layers(menu, null, { collapsed: false }).addTo(map);
  // The first server to answer is shown, unless one was chosen before; the first of the menu if none does.
  (function race() {
    let chosen = false, failed = 0;
    map.on("baselayerchange", function () { chosen = true; });
    function choose(layer) {
      if (!chosen) layer.addTo(map);
      chosen = true;
    }
    const zoom = map.getZoom();
    const tile = map.project(map.getCenter(), zoom).divideBy(256).floor();
    SERVERS.forEach(function (server, i) {
      const image = new Image();
      image.onload = function () { choose(layers[i]); };
      image.onerror = function () { if (++failed === SERVERS.length) choose(layers[0]); };
      image.src = L.Util.template(server.url, { s: "abc"[Math.abs(tile.x + tile.y) % 3], z: zoom, x: tile.x, y: tile.y });
    });
  })();

  // What is shown

  // By map, then by noise tables.
  const decoded = VIEW.maps.map(function () { return []; });
  let values = null, colours = null, lines = [], wanted = null, reception = null, isReception = false;

  const Cells = L.GridLayer.extend({
    createTile: function (coords) {
      const tile = document.createElement("canvas");
      const size = this.getTileSize();
      const ratio = window.devicePixelRatio || 1;
      const w = (tile.width = Math.round(size.x * ratio)), h = (tile.height = Math.round(size.y * ratio));
      if (!colours) return tile;
      const context = tile.getContext("2d");
      const image = context.createImageData(w, h);
      const origin = coords.scaleBy(size);
      // Projected every STEP pixels, and interpolated in between.
      const STEP = 16;
      const nx = Math.ceil(w / STEP) + 1, ny = Math.ceil(h / STEP) + 1;
      const points = [];
      for (let y = 0; y < ny; y++) {
        for (let x = 0; x < nx; x++) {
          const at = map.unproject(L.point(origin.x + (x * STEP) / ratio, origin.y + (y * STEP) / ratio), coords.z);
          points.push(project(at.lat, at.lng));
        }
      }
      for (let y = 0; y < h; y++) {
        const gy = Math.floor(y / STEP), ty = y / STEP - gy;
        for (let x = 0; x < w; x++) {
          const gx = Math.floor(x / STEP), tx = x / STEP - gx, k = gy * nx + gx;
          const mix = function (axis) {
            return (1 - ty) * ((1 - tx) * points[k][axis] + tx * points[k + 1][axis]) +
              ty * ((1 - tx) * points[k + nx][axis] + tx * points[k + nx + 1][axis]);
          };
          const cell = cellAt(mix(0), mix(1));
          if (cell < 0) continue;
          const isLine = ((x + y) / ratio) % HATCH < HATCH_WIDTH && RECEPTION[reception[cell]][2] &&
            (!isReception || reception[cell] === UNKNOWN);
          const share = isLine ? (isReception ? 1 : HATCH_SHARE) : 0, pixel = 4 * (y * w + x);
          for (let c = 0; c < 3; c++) image.data[pixel + c] = (1 - share) * colours[4 * cell + c] + share * HATCH_GREY;
          image.data[pixel + 3] = colours[4 * cell + 3];
        }
      }
      context.putImageData(image, 0, 0);
      return tile;
    },
  });
  const cells = new Cells({ opacity: OPACITY, maxZoom: 19, zIndex: 10 }).addTo(map);
  // The place asked for: a small dot that lets the clicks through.
  L.circleMarker(unproject(GRID.centre[0], GRID.centre[1]),
    { radius: 3, color: "#ffffff", weight: 1.5, fillColor: "#000000", fillOpacity: 0.8, interactive: false }).addTo(map);

  const mapMenu = document.getElementById("maps"), metricMenu = document.getElementById("metric");
  VIEW.maps.forEach(function (shown, i) {
    const share = Math.round((100 * shown.hours) / VIEW.maps[0].hours);
    mapMenu.add(new Option(shown.name + (i ? ": " + share + " % of the hours" : ""), i));
  });
  const METRICS = ["Lden", "Lnight", "LAeq"].concat(VIEW.levels.map(function (level) { return "Passes a day ≥ " + level + " dB"; }));
  VIEW.tables.forEach(function (tables, i) {
    const group = document.createElement("optgroup");
    group.label = tables + " noise tables";
    // Told again by each name: the closed menu does not show the group.
    const more = tables === "Official" ? "" : ", " + tables.toLowerCase();
    METRICS.forEach(function (name, metric) { group.append(new Option(name + more, i * METRICS.length + metric)); });
    metricMenu.add(group);
  });
  const ofReception = VIEW.tables.length * METRICS.length;
  metricMenu.add(new Option("Reception of the aircraft", ofReception));

  async function show() {
    const index = Number(mapMenu.value), shown = VIEW.maps[index];
    const isOfReception = Number(metricMenu.value) === ofReception;
    // Decoded all the same, for the cells of the map.
    const chosen = isOfReception ? LDEN : metricMenu.value;
    const metric = chosen % METRICS.length, tables = Math.floor(chosen / METRICS.length);
    const choice = (wanted = {});
    const found = await (decoded[index][tables] = decoded[index][tables] || decode(shown.data[tables], shown));
    reception = reception || new Uint8Array(await unpack(VIEW.reception));
    // Another choice was made meanwhile.
    if (choice !== wanted) return;
    values = found;
    isReception = isOfReception;
    colours = isReception ? receptionColour(values) : colour(values, metric);
    if (isReception) receptionLegend();
    else legend(metric, VIEW.tables[tables], shown.nights);
    lines.forEach(function (line) { line.remove(); });
    lines = (isReception ? [] : thresholds(metric)).map(function (threshold) {
      const style = Object.assign({ interactive: false }, lineStyle(metric, threshold));
      return L.polyline(contour(values, metric, threshold), style).addTo(map);
    });
    map.closePopup();
    cells.redraw();
  }
  mapMenu.addEventListener("change", show);
  metricMenu.addEventListener("change", show);
  show();

  map.on("click", function (event) {
    if (!values) return;
    const cell = cellAt.apply(null, project(event.latlng.lat, event.latlng.lng));
    if (cell < 0 || Number.isNaN(value(values, LDEN, cell))) return;
    const level = function (metric) {
      const v = value(values, metric, cell);
      return METRICS[metric] + " " + (Number.isNaN(v) ? "not known" : v.toFixed(1) + " dB");
    };
    const received = "Reception " + RECEPTION[reception[cell]][0];
    // Over the reception, no noise tables are chosen.
    const html = isReception ? received : "<b>" + level(LDEN) + "</b><br>" + level(LNIGHT) + "<br>" + level(LAEQ) + VIEW.levels.map(function (level, i) {
        return "<br>≥ " + level + " dB: " + value(values, PASSES + i, cell).toFixed(1) + " a day (" + values.passes[i][cell] + ")";
      }).join("") + "<br>" + received;
    L.popup().setLatLng(event.latlng).setContent(html).openOn(map);
  });

  const summary = document.getElementById("summary");
  function explain(event) {
    event.preventDefault();
    summary.hidden = false;
    if (event.target.id !== "method") document.getElementById("levels").scrollIntoView();
  }
  // On the whole line, which is written again, with its links, each time the base map changes.
  map.attributionControl.getContainer().addEventListener("click", function (event) {
    if (event.target.id === "method") explain(event);
  });
  document.getElementById("legend").addEventListener("click", function (event) {
    if (event.target.className === "levels") explain(event);
  });
  document.getElementById("close").addEventListener("click", function () { summary.hidden = true; });
})();
