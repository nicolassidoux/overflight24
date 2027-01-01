# Method

How the program goes from the tracks of the aircraft to a noise map, with the values it uses and what the result is
worth. The method of reference is **ECAC Doc 29, 5th edition** (cited below as D29, volume 2 unless said otherwise),
applied to observed tracks instead of standard ones.

In short:

1. The positions near the place are read, cleaned and cut into flights (sections 2 to 4).
2. Each aircraft is given the noise data of its type, or of one that stands for it (section 6); a take-off is given its
   weight by the length of the trip (section 5).
3. The way an aircraft moves tells the thrust of its engines, and the noise tables tell the sound for that thrust
   (section 7).
4. That sound is carried to each cell of the map, in the weather of the hour (section 8), and added up into averages and
   numbers of passes (section 9).

The levels are usually too low, by a few decibels: section 10 lists the limits, section 11 compares the levels with what
microphones measured.

Contents:

1. [How a choice is made](#1-how-a-choice-is-made)
2. [Data](#2-data)
3. [The grid](#3-the-grid)
4. [Cleaning the tracks](#4-cleaning-the-tracks)
5. [Movements and trips](#5-movements-and-trips)
6. [Which ANP aircraft](#6-which-anp-aircraft)
7. [The sound at the source](#7-the-sound-at-the-source)
8. [The sound on the ground](#8-the-sound-on-the-ground)
9. [The map](#9-the-map)
10. [What the result is worth](#10-what-the-result-is-worth)
11. [Against noise stations, and the calibrated maps](#11-against-noise-stations-and-the-calibrated-maps)
12. [The fast computation, if asked for](#12-the-fast-computation-if-asked-for)
13. [Precision, graphics card and duration](#13-precision-graphics-card-and-duration)

The words used:

| Word | Meaning |
|---|---|
| ANP | the noise and performance data of the aircraft: for each, its level by thrust and by distance |
| proxy | the ANP aircraft that stands for a type |
| state vector | what is known of an aircraft at an instant: its position, altitude, speed and direction |
| LAmax, or peak | the highest level of a pass, in dB(A) |
| SEL, or energy | all the sound of a pass, as if it lasted one second |
| LAeq, Lden, Lnight | averages of the sound of a period (section 9) |
| pass | an aircraft heard at a place, from its approach to its going away |
| flow | a direction in which the runways are used (section 5) |
| summary | the tables of the page behind its link *Method and limits* |

A former program came before this one. Its specification, with the reasons and the measures behind many choices, is
kept by the author with the history of that time, and is not published.

## 1. How a choice is made

The first rule that applies wins:

1. What was observed is kept; no aircraft is dropped in order to lower a level.
2. Where the project can be more precise than D29 (the weather of the hour instead of a yearly average), it is,
   whichever way the level moves.
3. Where D29 says what to do, it is done, even if another choice would be quieter.
4. Where D29 is silent or ambiguous, the **quieter** choice is taken.
5. Where the direction of the effect is unknown (a threshold, a window), a measure decides.
6. What cannot be computed is left out, counted, and its share is told.

So a critic cannot call the choices inflated. This does not make the map a lower bound: the data have their own errors.

## 2. Data

| Data | Source | Notes |
|---|---|---|
| Positions | adsb.lol daily releases (GitHub `adsblol/globe_history_<year>`), ODbL 1.0 | one trace per aircraft and UTC day |
| Aircraft types | OpenSky aircraft database, edition of August 2025, and the adsb.lol traces | where both give the same type, the entry of OpenSky, for its model; where they differ, section 6 |
| Noise and performance | ANP tables of Directive (EU) 2015/996 as amended by (EU) 2021/1226 | extracted in `reference/cnossos-eu-anp`. Not the EASA release 2.3, whose terms forbid publishing |
| Calibration, with `--anp-data calibrated` or `both` | made by the project from the measures of noise stations | `reference/noise-calibration`, section 11 |
| Substitutions | EASA spreadsheet of 2018-02-22 | which ANP aircraft stands for which type, with a correction in dB; extracted in `reference/easa-substitutions` |
| Substitutions of the project | EASA certified noise levels, issues of October and November 2026 | for the types that table lacks (section 6); made in `reference/own-substitutions` |
| Terrain | Copernicus DEM GLO-30, 2021 release | a surface model: buildings and trees included; where there is no tile, the sea |
| Geoid | EGM2008, 2.5' grid (`us_nga_egm08_25.tif`) | bilinear interpolation |
| Airports | OurAirports | the position of an IATA code |
| Time zones | the boundaries of `tzf-rs`, the rules of the IANA database by `jiff` | both built into the program |
| Weather | NOAA GHCNh 1.1.0, the nearest station that has the hour, among three within 100 km | some 3 days late, with gaps |

**Reading adsb.lol.** The instant is that of the position. A point outside the UTC day of its release is ignored. An
address beginning with `~` is not an ICAO address and is rejected. An altitude of `"ground"` means on the ground, where
the track is absent (readsb gives the heading instead). An altitude flagged geometric is not a pressure altitude. The
geometric altitude is above the WGS 84 ellipsoid.

**Which traces are read.** An archive holds every aircraft of the world, and its heatmaps: where all of them were, in
slices of 10 s. The heatmaps of the whole period are read first, and then only the traces of the aircraft they show
within **70 km** of the limit where aircraft are followed (section 3), on any of the days. readsb draws the heatmaps
from the traces, and leaves out only the points less than 10 s after one it has kept: an aircraft is then some 3 km
further at most, unless its positions jump. The 70 km are our choice, wide since they cost little. Measured on 14
airports of the world and four days of 2026, 74 000 aircraft of a day within 130 km of an airport: 7 were over 5 km
further in the heatmaps, 1 over 70 km, each with a single point near, a false position. If a heatmap is missing, damaged
or lacks a slice, every trace of the period is read. Where the heatmaps choose the traces, they also tell the hours in
which an aircraft was seen anywhere (section 9), and a damaged trace far from the map is not noticed.

**Weather of an hour**: interpolated at hh:30Z between the observations around it; refused where they are more than 6 h
apart. The pressure comes from the station, else from the QNH; the humidity from the dew point (Magnus: 6.112 hPa,
17.62, 243.12 °C); the wind is interpolated by components. Left out: a value that GHCNh or its source flags as wrong or
by a code of unknown meaning, an instant given twice with two values, and a temperature, a dew point or a wind more
than 15 °C or 20 m/s away from both its neighbours, if these agree with each other (our choice: no weather goes and
comes back so fast; of 5.5 million values of 66 files, some 60 are so, such as 51.8 °C in Iceland between 11.3 and
11.1). The pressure is not judged: some stations give two in turn.

**What is refused**, with an error that tells why:

- a period that ends today or later, since a day is published once it is over; or whose last hours are too recent to
  have their weather;
- a place whose terrain Copernicus does not publish (Armenia, Azerbaijan and their borders), one without a weather
  station within 100 km, one whose local time is not a whole number of hours from UTC (India), and one south of 80° S or
  north of 84° N;
- a map too large for the memory (section 13).

A day that adsb.lol did not publish is left out of the map, and named before the start. So is the day after the period,
where it lacks: without it, the trips under way at the end are not seen to theirs (section 5).

## 3. The grid

Square cells in the UTM zone of the centre of the area (official zones, Norway and Svalbard included), on a lattice
whose boundaries are whole multiples of the cell size. A cell belongs to the area if its centre is inside. Positions are
rounded to the millimetre before any decision, so that every platform agrees.

The ground of a cell is the mean of the terrain samples in it; a cell too small to hold one is interpolated at its
centre.

Aircraft are kept up to **30 km outside** the area: the distance at which the loudest falls below 30 dB(A), the level
below which a pass is not counted.

## 4. Cleaning the tracks

1. **Bounds**: pressure altitude −2 500 to 60 000 ft, geometric altitude −1 000 to 20 000 m, ground speed 0 to 1 000 kt,
   vertical rate ±20 000 ft/min. A state vector with one of them out of bounds is dropped.
2. **Repeats**: same address and same instant of position; the first is kept.
3. **Path**: per address and between two gaps over 300 s, the longest sequence of compatible positions is kept, two
   being compatible when their distance is at most 350 m/s × dt + 1 000 m, or 200 m/s × dt + 1 000 m if one of them is
   on the ground (our choice: the rules of the air allow 250 kt, 130 m/s, under 10 000 ft), and the difference of their
   pressure altitudes, and that of their geometric altitudes, where both have one, 20 000 ft/min × dt + 1 000 ft (40
   predecessors looked at).
4. **Flights**: an address is cut by a gap over 300 s, or by a change of callsign (an absent callsign never cuts) if
   the aircraft has been on the ground since the last one. Some light aircraft send two callsigns in turn: cut at each
   change, a flight low at that moment was given a take-off in the air, with its roll at full power under the descent.
5. **False positions by altitude**: a flight is dropped when at least 5 of its state vectors have a difference between
   geometric and pressure altitude more than 600 m away from the line of their hour (below). It catches spoofed GNSS.
6. **False ground**: in cruise, an aircraft is at times said on the ground, for some seconds to a minute. Such a point
   is dropped when its geometric altitude is over 200 m above the ground under it; when it has none, when the last
   geometric altitude of its flight before it, or the next one after it, sent or estimated (below), is over that ground
   by more than 200 m + 30 m/s × dt. Such points without an altitude of their own that follow each other are dropped
   together, and the flight is cut again if this leaves a gap. Of 110 000 points on the ground that give theirs (Munich
   and Lisbon, 7 and 8 July 2026), over 99.9 % are within 50 m; of 825 times on the ground that give none (Chicago,
   Minneapolis and Paris, July 2026), 821 agree with the flight around them and 4 would ask for over 150 m/s.
7. **Speed**: in half of the take-offs, the first point in flight repeats the last speed on the ground, 11 to 41 kt too
   slow (medians at Paris, Minneapolis and Munich, against the positions): a point in flight that repeats it takes the
   first other speed after it in the flight, and makes no sound without one. Kept, an aircraft that had stopped before
   its roll would leave the ground at 0.1 kt with its engines at full power: one did, and made 83 % of the energy of
   January 2026 at Mankato.
8. **Too slow to fly**: any other point in flight under 20 kt over the ground is dropped, and so is one that repeats
   the speed on the ground when no point that flies follows it: jets parked at Farnborough say by moments that they
   fly. Of 99 000 such points of aeroplanes, over the world on 18 July 2026, whose speed can be told from the positions
   around them, 95 % move at less than 25 kt by these too, as an aircraft parked or taxiing, and 4 % at least 30 kt
   faster than they say; from 25 kt, most fly as slowly as they say. Some light aircraft send for a second, in flight,
   a speed of 0.7 kt with a geometric altitude of 0: kept, each such point was a flight at full power, nearly stopped,
   at ground level, and the highest level of its month for kilometres around.
9. **Ceiling**: above 10 000 m over the ground, a state vector is ignored.

An airborne state vector without any altitude is dropped. The sea is at 0 m. Outside the map, where the ground is not
read, heights are counted from the highest ground of the map.

**Geometric altitude, when missing**, is estimated from the pressure altitude: for each hour a line, *difference = a + b
× pressure altitude*, fitted by least squares on the airborne state vectors over the area that have both (at least 30;
three fits, rejecting beyond 40 m between them). An hour without a line borrows the nearest. Error: 7 m median, 87 m at
the 99th percentile. **Height** = geometric altitude − (elevation + undulation) of the cell.

**Vertical rate**: the median of the slopes between pairs of points (Theil-Sen) of the pressure altitude over a window,
since the rate the aircraft sends lags. The window is ±15 s, widened up to ±90 s until it holds 3 points spanning 10 s.
The same window serves the acceleration and the turn.

## 5. Movements and trips

**Take-offs and landings** are seen by the change between ground and air. Where the ground was not received, one is
inferred: a take-off from the first point of the flight, a landing from its last one, if that point is over the map, at
most 300 m high, and the aircraft climbs away from it or descends to it (over 1 m/s, or 50 m of altitude in some 30 s).
The point of contact is extrapolated along the track, at most 3 000 m away. Only the first take-off and the last landing
of a flight over the map count.

**Trips** give the weight of a departure, so they are followed beyond the area. A take-off is at or under 2 500 ft
after a silence (600 s), or at or under 15 000 ft, above the highest airports, after the ground (180 s). It climbs
above 6 000 ft within 20 min, or as much higher as it began above 2 500 ft. At an airport above 2 500 ft where the
ground is not received, no trip is seen, and every departure is computed as a short one. The trip ends at a landing, at
the end of a descent, at a stop, or is not seen to its end. A break over 300 s is bridged when the speed it implies is
200 to 650 kt and the aircraft was at or above 10 000 ft before it. Length: great circle on a sphere, never under the
farthest reached. Some 86 to 97 % of departures are seen to their end. The points of a trip are not cleaned as those
near the map: one falsely said on the ground in cruise ends it, and its departure is taken for a lighter one.

**Flows** (which runway direction is in use): a histogram of the tracks of the movements, smoothed (Gaussian, 4°); a
peak holding at least 3 % of them within 15° is a flow, to which a movement within 5° belongs. An hour uses a flow with
at least 3 movements and 10 % of its own; under 3 movements the hour is unknown. The hours unknown, and those without
any flow, have no map of their own: they count in that of the whole period, and the summary tells how many they are.

## 6. Which ANP aircraft

**The type of an address.** OpenSky and the traces do not always agree: an address, or a registration, passes to another
aircraft, and the database of OpenSky is the older. The type of the traces is taken, without a model, unless they give
another registration than OpenSky and the aircraft sends that of OpenSky as its callsign. Measured on three days of
2026, the whole world: of 4 111 addresses with two types, 345 had one, and one only, that the speed or the category sent
made impossible, that of OpenSky 332 times. Where the registrations differ and the aircraft sends one of them, it is
that of the traces 83 times and that of OpenSky 20. An aircraft that sends, on one day of the period, the category of
the helicopters (A7) and whose type has noise data is left out, its type not known: the registers give it that of an
airliner that had the address.

**The aircraft of a type.** Type designator, then the substitution of the project (below), else that of EASA, then ANP
aircraft (the *proxy*). The model found in the registry selects the airframe variants; their mean correction is taken.
Several proxies possible: the quietest. No substitution: the type itself if it is an ANP aircraft. Otherwise the
aircraft is left out and counted, the types most seen named in the summary. **Helicopters have no data and are
missing**, as are the home-built and the ultralights without a certified version.

**The types EASA's table lacks** (it is of 2018) are given a proxy by the method of D29 volume 1, 6.4.4: the nearest ANP
aircraft by engines, mass, thrust and certified levels, corrected by the difference of the certified levels (its method
A). Four of its entries are replaced: the three of the ATR 72 (AT72, AT73, AT75), to which it gives the HS 748, take the
ATR 72, in the ANP tables since; the C-130, which the directive lacks, takes the L-188. What D29 leaves open, and what
we chose:

- **Several variants**: the mean of their corrections. D29 (volume 2, G5) allows it, or the largest.
- **A large correction**, a sign of a poor proxy for D29, which sets no threshold: over 5 dB, another proxy or none,
  unless the ANP has nothing nearer (the next point), or this one is of the same family or the one EASA gives to that
  family (E190-E2, E195-E2, A319neo, ATR 72-200, Learjet 40).
- **Light piston aeroplanes**: four ANP aircraft stand for them, the Cessna 172R and 182H, the Twin Comanche and the
  Baron 58P; the nearest in mass, or the other one if it is over 5 dB away. The ANP has nothing lighter: the
  ultralights, the touring motor gliders, the smallest two-seaters and some twins keep the nearest, 5 to 12 dB louder
  than they are. So do the single turboprops of Piper and, louder than their own by some 6 dB, the Piaggio P.180 and the
  Bellanca Viking. Right in a climb, where they were certified; less sure elsewhere.
- **Left out by choice**: most military aircraft, and the gliders.
- **No certified level**: left out (C-130J), though D29 allows a proxy without correction.
- **Another place of the engines**: the Dornier 328JET, under the wing, takes the Citation Sovereign, whose engines are
  of the same family but at the tail.

**What the summary tells**: the share of the positions counted by a published table (the directive or EASA), by the
table of the project corrected by 5 dB at most, and by the same corrected by over 5 dB. Those are the least sure, but
for the few of the same family as their proxy (A319neo, E190-E2). It tells who chose the proxy, calibrated or not.

**What it is worth**: nine corrections of EASA, made again from the levels of 2026 (A319, A320neo, A321neo, A350-900,
E175, Challenger 300, 787-9, G650, Dash 8-400), come out within 0.7 dB, but for the Challenger 300, 1.7 dB away on
departure. Small turboprops are less sure: certified by one level, which serves both phases, it varies with the
propeller and the mass by up to 8 dB within a type (King Air 90). An error of some 4 dB is possible, for the light
piston aeroplanes too (section 11).

## 7. The sound at the source

For each airborne state vector (D29 appendix B, run backwards: from the path to the thrust):

1. **Phase**: departure above +1 m/s, approach below −1 m/s; level flight takes the phase before it, else after it. A
   flight wholly level is a departure.
2. **Weight**: departure, the ANP default weight for the length of the trip (D29 stage lengths); a trip not seen to its
   end, the distance flown so far; unknown, stage length 1; longer than the table, its last; never over the maximum
   take-off weight, which the table exceeds for five aircraft. Approach, 90 % of the maximum landing weight.
3. **Acceleration and turn**: least squares over the window, points on the ground left out. Bank = arctan(V·ω/g);
   unknown turn, zero.
4. **Air**: temperature of the station less 0.0065 K/m, pressure from the pressure altitude. The vertical rate is
   corrected by T/T_standard. Airspeed = ground velocity − wind (that of the ground, at every height; one without
   direction is taken as a headwind).
5. **Flaps**: those of the ANP default procedure at that speed; none named, the cleanest.
6. **Thrust** = weight × (R·cos γ / cos ε + sin γ + a/g), per engine and over δ. Bounded above by the maximum take-off
   thrust (hot air included, eq. B-9 to B-12), below by the idle of the ANP data, else by one pound.
7. **Noise tables**, LAmax and SEL at ten distances: linear in the thrust, extended beyond the table by at most 5 dB.
   Then the correction of the substitution, that of the calibration for the calibrated maps (section 11), and for the
   SEL 10·lg(160 kt / ground speed). Tables read at a rotational speed (4 light pistons) cannot be used.

**Take-off roll**: from the last point under 10 m/s; thrust = maximum take-off thrust at each speed × the median share
used in the climb between 30 and 240 m (none, 1). A roll not received is rebuilt: length by eq. B-16 and B-17. Of one
received in part, what comes before the first point takes the share (v / lift-off speed)² of that length, v being the
speed there and the other that of the tables (eq. B-15), over the ground. **Landing roll**: down to taxi speed, with the
reverse thrust of the ANP procedure, linear in the speed; not received, it takes the lengths of the procedure; in part,
what is left takes the share (v² − taxi²) / (v0² − taxi²) of the length of its deceleration, which begins at v0. Neither
share is over 1. A touch-and-go, on the ground between two points in flight, is not rebuilt. What is rebuilt is laid
along the track from the true north, not turned to that of the plane: 2° at Munich, some 75 m after 2 km.

The acceleration seen does not serve. In half of the take-offs, the first point in flight repeats the last speed on the
ground, and the start came out up to 14 km too far back, once some 90 km. Measured on take-offs received whole and cut
at 25 m/s (716 at Munich, 7 and 8 July 2026): the error on the part lacking has a median of 36 m by the tables and 78 m
by the acceleration seen, and one in a hundred is over 780 m and 2 250 m. The landings (825) say little, their end being
mixed with the taxi: the two are as good, and that of the tables is bounded.

## 8. The sound on the ground

For each segment between two state vectors of a flight and each cell within 30 km (D29 chapter 4):

1. A segment longer than 60 s, or at rest, is ignored: the path is not known. Sources are at least 1 m above the ground.
2. Segments are cut at D29's heights (18.9 to 1 289.6 m) and where the speed changes by more than 20 kt.
3. Level (LAmax) at the nearest point, energy (SEL) with the finite segment correction, distances floored at 30 m,
   extended beyond 7 620 m. Ends in two different phases: the quieter.
4. Engine installation effect, lateral attenuation (soft ground everywhere), directivity behind a take-off roll (eq.
   4-24, 4-25), reduced fraction ahead of a landing roll (eq. 4-21b).
5. Air of the hour: impedance at the elevation of the cell (eq. 4-6, 4-7), absorption by ISO 9613-1 instead of the
   reference atmosphere (appendix D). D29 recommends SAE ARP 5534: the change differs by less than 0.1 dB in the case
   D29 gives. The directive lacks the upper bands of the A350-941 and ATR 72 spectra: they are taken from the nearest
   spectrum of the same engine kind and count.
6. **Passes**: a flight makes a new pass at a cell when its level has fallen by over 10 dB and risen again by as much. A
   pass keeps its maximum and its energy. Below 30 dB(A) it is dropped.

How precisely this is computed, by what and in how long: section 13.

**Not applied**: runway gradient, extra noise of reverse thrust (D29 gives no value), screening by the terrain,
refraction by wind and temperature.

## 9. The map

Per cell, for each combination of flows used in an hour: the energy of the day, of the evening and of the night, and the
passes at or above 50, 55, 60, 65 and 70 dB(A). The hour, in UTC, is the unit of the period, of the weather and of the
flows; the sound of a segment is of the hour it begins in, a pass of the hour of its highest level. Everything shown is
made from these sums, always on energies, never by averaging decibels:

- **LAeq**: mean energy over the hours present.
- **Lden**: the same with +5 dB from 19:00 to 23:00 and +10 dB from 23:00 to 07:00, local time of the place.
- **Lnight**: mean energy over the hours present from 23:00 to 07:00, local time. A map without any has none.
- **Passes a day** at or above a level: 24 × passes / hours present.

An hour with no state vector anywhere, or without weather, is missing: listed and left out of the averages. An hour
partly received counts whole.

**The page** opens on the Lden. Its contours:

| Metric | Contours |
|---|---|
| Lden | 45 dB, the WHO guideline; 55 dB, the EU noise maps |
| Lnight | 40 dB and 50 dB, from the same |
| LAeq | none |
| Passes a day | 5, 20, 50 and 100 |

It has one map for the whole period and one for each combination of flows, those under 5 % of the hours put together.
With `--anp-data both`, each is there by the official and by the calibrated tables (section 11). The legend says whether
the map shown follows D29. A click on a cell gives its values. The base map comes from OpenStreetMap servers. The page
carries the summary, the limits and the credits. What the colours mean: [COLOURS.md](COLOURS.md).

**The reception** has its own map, on the same cells and for the whole period; the levels are not corrected by it. An
aircraft never received leaves no trace: only the flights lost on the way tell a poor reception, and without enough of
them it is said not known. On a lattice of 5 km, the flights within 10 km of each point are counted, over the map only,
and a cell takes the counts of the four points around it, linearly. Near a point, a flight is lost or else received:

- *near the ground*: lost, if what was received begins or ends (over 300 s of silence, and not at an end of the period)
  between 300 and 3 000 m, and the altitude of the aircraft is 150 m higher within 300 s of it; received, with a point
  on the ground or at most 300 m high, unless the aircraft was heard on the ground alone;
- *in altitude*, over 3 000 m: lost, along a silence of 2 to 20 min flown at 50 m/s or more; received elsewhere. An
  aircraft lost there for good is not counted.

The reception is *poor even in altitude* where half of the flights or more are lost there; else, by the share lost near
the ground, *poor* from 50 %, *fair* from 30 %, *good* under it; *not known* with under 5 flights near the ground. Nor
is it said poor in altitude with under 5 there. The maps of the levels are hatched where it is poor or not known, and
the legend warns when the centre is there. The distances and the thresholds are our choice. The thresholds stand in the
gap between two groups of airports, by the share lost near the ground at their centre, from 1 to 4 July 2026: O'Hare,
Minneapolis, Munich, Lisbon, Orly and Haneda, 1 % at most; Paris-CDG 3 %; Augsburg 15 %; then Keflavik 79 %, Beauvais
and Rouen over 99 %. It changes with the days.

## 10. What the result is worth

An estimate, with **no regulatory validity**. To be told wherever a level is shown:

- **The levels are too low**, pass by pass, by some 1.3 to 4.8 dB depending on the airport and the phase (section 11);
  the A320, 737 and Embraer families the most, the 777-300ER, 787 and 767 less. Each dB is some 20 % of the area of an
  Lden contour.
- **Poor reception reads as silence.** The map of the reception (section 9) tells where, but not the aircraft that were
  never received, nor a receiver down for some days of a longer period.
- **An hour partly received** counts whole: too low where the receivers were down.
- **Thrust is inferred**, not observed: it rests on a weight and flaps taken from rules. It is the largest error of
  ours.
- **Missing aircraft**: helicopters, gliders, most military aircraft, types without ANP data, addresses whose type is
  not known. Around Munich, some 9 % of the positions in January 2026 (no noise data 7, type not known 2) and 20 % in
  July (15 and 5); helicopters are some 7 % and 6 %, estimated on two days and four.
- **The weather of one station at a time**, near the ground: no inversion, no wind aloft.
- **Soft ground everywhere**: too quiet beside a track over water or hard ground. Beside a runway, too quiet after
  touchdown.
- **False positions** that keep a right altitude are not seen.
- **A take-off said in flight from the runway**: an aircraft that never says it is on the ground has its whole roll
  rebuilt behind its first point, even when it is already fast there. The roll begins too far back: by 1.2 km for a 727
  at Southend.
- **A take-off first received after its first turn**: the roll is laid straight behind the first point, so beside the
  runway, up to 3 km away. At Ocean Reef, in Florida, whose ground is not received, such rolls make a star around the
  runway.
- **Passes under a circuit**: an aircraft that comes back before its level has fallen by 10 dB makes one pass, not two.
- **The edge**: on cold humid days, sound carries a little further than 30 km.
- Above some 3 000 m, D29 is used beyond its domain.

The computation itself was checked against the reference cases of D29 volume 3. The 99 levels (SEL) taken from its
workbook are found within 0.02 dB, by a test of the program. The thrust gives levels within 0.3 dB in the middle of a
departure step and 0.7 dB of an arrival step, up to 4.5 dB for some seconds at a change of step.

## 11. Against noise stations, and the calibrated maps

The levels were compared with those of noise stations at six airports, pass by pass. By the official tables, they are
too low at all six. The calibrated maps, made on demand, correct the tables by what the stations measured. The
comparisons are explorations, not a validation. Those of this section, but for that of the light aeroplanes, are in
`docs/calibration`: their rules, figures and scripts.

### The official tables are too low

The six airports are heard by four networks and a private station. On days already seen, model less measure, energy,
median of the passes; the interval, at 95 %, from the days drawn again:

| Airport | Approaches: passes, days | Official | Calibrated | Departures: passes, days | Official | Calibrated |
|---|---|---|---|---|---|---|
| Paris-CDG | 8 659, 34 | −3.9 dB (−4.0 to −3.8) | −0.2 dB | 8 346, 43 | −3.9 dB (−4.3 to −3.5) | −0.2 dB |
| Tokyo-Haneda | 642, 3 | −3.8 dB (−4.1 to −3.8) | −1.2 dB | 179, 4 | −3.8 dB (−4.3 to −3.2) | −1.8 dB |
| Minneapolis | 24 629, 41 | −2.2 dB (−2.3 to −2.0) | +0.7 dB | 25 068, 41 | −3.6 dB (−3.8 to −3.5) | −0.7 dB |
| Chicago-O'Hare | 30 945, 18 | −2.3 dB (−2.5 to −2.2) | +0.6 dB | 14 853, 18 | −2.9 dB (−3.1 to −2.8) | −0.4 dB |
| Paris-Orly | 1 896, 8 | −1.3 dB (−1.9 to −0.9) | +1.8 dB | 1 384, 8 | −2.2 dB (−3.1 to −1.4) | +1.0 dB |
| Lisbon | 761, 3 | −4.8 dB (−4.8 to −4.6) | −1.3 dB | 842, 5 | −2.7 dB (−3.1 to −1.8) | +1.2 dB |

The first three gave the values, so their calibrated gaps prove little. The last three had no part in them: within 2 dB,
and of both signs in approach. So the values are not moved for one airport. With three to eight days, the intervals of
Haneda, Orly and Lisbon are only a hint; Lisbon is one meter of type 2 (1.5 dB) on a terrace. Sources of the measures:
Bruitparif (Paris-CDG and Orly); the ministry of transport of Japan (Haneda); the airports of Minneapolis-Saint Paul and
of Chicago-O'Hare; Data: Lisbon Finals (lisbonfinals.com), CC BY 4.0.

**Two sources say the contrary, and were set aside.** A citizen's sensor near Schiphol, 14 dB under the model, which
hears each aircraft for some seconds only: masked, probably. It was set aside once its result was known. And the new
system of Bruitparif around CDG, which gives no event one by one and reads 1.4 to 2.1 dB less than the former one at the
same place, not explained. If it were the right one, half of the gap of CDG would go; those of the other airports would
stay.

**What differs is the station, more than the aircraft.** In approach, from −4.1 to −1.0 dB among 10 stations of
Minneapolis, from −5.9 to −0.6 among 17 of Chicago (100 passes or more each). Orly and CDG, one network and the same
kind of instruments, are 2.6 dB apart. Neither the continent nor the distance explains it: both were predicted, and
failed. The cause is not known.

**The faster the approach, the more the tables are too low.** Within a station and a type, over 12 423 approaches at
four airports, the gap widens by 8.4 dB for twice the speed over the ground (6.6 at Orly to 11.6 at Minneapolis): some
2.4 dB from 140 to 170 kt. This is what the noise of the air on the airframe would do, which grows with the speed, where
the tables know the thrust and the distance, and D29 corrects the speed for the duration alone. The cause is a likely
one, not proven.

**The braking was suspected and is refuted.** At Gonesse the aircraft that brake most are also the furthest under. At
Chicago, with the speed held, 10 kt of braking change nothing: 0.0 dB (−0.3 to +0.3), over 6 422 approaches.

What else is known of the gap:

- **Suspected cause, not proven**: the ANP tables themselves, which render poorly the noise of flaps and gear on
  approach.
- **Set aside by measures**: the matching, the thrust on approach, the propagation, the heights, a bias of one network.
- **Networks disagree** among themselves by some ±1.5 dB. Their energy covers only the event above the background: the
  whole pass of the model holds some 1.2 dB more.
- **Seasons**: the air makes July quieter than January far from the tracks. Minneapolis shows it, Paris does not.
- **A published study** at San Francisco (Rindfleisch et al., JASA 155(3):1928, 2024), another program with the same
  tables, finds −2.7 to −3.6 dB on arrivals.

### The calibrated maps

By default the levels are those of the official tables. With `--anp-data calibrated`, a value is added to the peak and
to the energy of every pass, by ANP aircraft and phase (`reference/noise-calibration`): this leaves D29, and goes
against rule 4 of section 1 on purpose. The choice of the ANP aircraft of a type does not depend on it.
`--anp-data both` puts the maps of both in the page, each computed in full: a louder level is followed further, and its
passes end elsewhere. The legend and the limits say that the calibrated levels are outside D29, the name of the file
that they are there. With both, the passes at the points of `--points` are those of the official tables.

**How it was made** (`docs/calibration`). The passes the program computes at each station are matched one by one with
the events it measured: 38 days at Paris (two stations), 25 at Minneapolis (without its station 28, set aside before), 4
at Tokyo-Haneda, all of 2026. On 18 of them the next day was not at hand to follow the trips: their departures from
10:00 UTC on are left out. Only the groups of an airport, an aircraft, a phase and a band of distance of which the
stations record 80 % or more serve: 36 149 passes. The value is the opposite of the median gap of the peak, the airports
weighing the same beyond 100 passes. 30 jets were measured in one phase at least; the others take the median of those
measured, +3.1 dB for a departure and +3.2 dB for an approach. Propeller aircraft, not measured, keep their official
levels.

**What it is worth**, model less measure, median of the passes, on 23 days that had no part in it, opened once with the
table frozen. No station of Chicago had a part in it. A first table, wrong for the long trips, had been judged so on 29
other days:

| Airport | Phase | Peak, official | Peak, calibrated | Energy, calibrated |
|---|---|---|---|---|
| Paris-CDG | approaches | −4.3 dB | −0.7 dB | −0.5 dB |
| Paris-CDG | departures | −4.6 dB | −0.8 dB | −0.5 dB |
| Minneapolis | approaches | −2.5 dB | +0.3 dB | +0.4 dB |
| Minneapolis | departures | −3.5 dB | −0.5 dB | −0.9 dB |
| Chicago-O'Hare | approaches | −1.8 dB | +1.2 dB | +0.6 dB |
| Chicago-O'Hare | departures | −2.6 dB | +0.1 dB | −0.5 dB |

- **At an airport not measured**, a phase may be off by some 1 to 2 dB, an aircraft by some 3 dB.
- **Chicago is a weaker proof**: its events are given to the minute. With the clock moved by 7 min, 34 % of the passes
  still find an event, for 70 % with the right one. The medians by airport hold, those by aircraft less.
- **Approaches**: at Paris and Minneapolis the gap grows with the distance, some 2 dB at 300 m and 4 dB at 600 m. One
  value cannot follow it: rather too loud near a runway. Chicago does not show that growth.
- **An ANP aircraft may stand for several types**, which do not ask for the same value: the 737700, for the 737-700 and
  the A220-300.
- **Few passes** make some values, the 767400 and the 737400 above all: the table gives their number.
- **An aircraft not measured** is off by some 1 dB in the middle, up to 6 dB at worst (the CL601 on departure, had it
  not been measured).
- Few stations, up to 3 km from the aircraft: nothing is known further away, nor for the rolls on the ground.
- **The reach stays 30 km** (section 3), though the levels rise by up to 5.5 dB: the faintest sound of the loudest is
  cut.

### Finer forms, set aside

Both were computed on days already seen, after the calibration (`docs/calibration/trials`).

**A value by type was set aside.** Types of one ANP aircraft do differ: the A220-300 is further under than the 737-700,
whose data it takes, by 0.9 dB at Minneapolis and 1.7 at Chicago (approaches, peak). But one type differs more from an
airport to another: the same A220-300, −5.6 dB at CDG and −1.4 at Minneapolis. Over 113 321 passes, the gap left on an
airport that had no part in the values is 1.24 dB by ANP aircraft and 1.23 dB by type; 0.3 dB better had been asked
beforehand.

**A correction by the speed was set aside.** It was tried on the approaches: on an airport left out, 1.23 dB in place of
1.35, better at three and worse at Orly and Lisbon; 0.3 dB better had been asked.

### The light piston aeroplanes

The calibration does not touch them. They were compared at four stations of Sunnyvale (California), the levels of each
second over nine days of October 2026; the passes chosen by their distance alone, under 1 000 m, and the background
taken out:

| Phase | Passes | Peak | 95 % interval |
|---|---|---|---|
| Departures | 39 | −1.9 dB | −2.8 to −1.4 |
| Approaches | 54 | −6.6 dB | −8.1 to −5.4 |
| Approaches of the other aircraft, to compare | 228 | −2.8 dB | −3.4 to −2.4 |

A third of the light aeroplanes did not rise above the city: they count as the background, which widens the gap; at the
quietest station, −3.4 dB on 15 approaches. The tables suppose a descent near idle, where many descend with power:
suspected, not proven. Mostly Cessna, Piper and Cirrus. Source of the measures: City of Sunnyvale.

## 12. The fast computation, if asked for

By default the sound of every segment is computed at every cell. With `--fast`, which is for the computers without a
suitable graphics card and is refused without `--cpu`, that of the segments far from a cell is computed at fewer places:
this leaves D29, for the time it saves only. The title, the legend, the name of the file and the limits of the result
say that it was used. Cells over 500 m are refused, for want of a gain.

1. The map is cut into blocks of up to 2 km, then of a half and of a quarter of that, of two cells at least. A block
   serves for the segments further than 4 times its side: beyond 8, 4 and 2 km with cells of 250 m. Nearer, the cells
   are computed one by one, as in section 8.
2. The level and the energy of a segment are computed at the four corners of the block, at the lowest and at the highest
   ground around each; once, at the middle one, where they are within 200 m.
3. They are summed there over a pass. At its end, the sum is spread over the cells: in decibels, linear with the height
   of the ground, then with the place between the corners.
4. The passes are told apart by the mean level at the corners of the widest block, and near a segment, at the cell
   itself. Where the far sound is the loudest, a pass is of the hour of the highest mean.
5. A segment under 10 dB(A) at a place is left out. The 30 km of section 8 are counted to the centre of a block of the
   widest size.

The passes at the points of `--points` are always computed as in section 8: they may differ a little from the map.

**What it is worth**, against the full computation, on 14 July 2026. The gain is that on the time of the sound; the
errors are those of the LAeq of the day, at the worst cell; the passes are those over 50 dB(A), in all, then at the
worst cell:

| Place, radius | Cells | Faster | Worst cell | Worst over 35 dB | Passes, in all | At a cell |
|---|---|---|---|---|---|---|
| Munich, 100 km | 500 m | 2.0 times | 0.47 dB | 0.08 dB | +0.03 % | 4 |
| Munich, 100 km | 250 m | 4.5 times | 0.62 dB | 0.11 dB | −0.02 % | 9 |
| Munich, 50 km | 100 m | 17 times | 0.26 dB | 0.17 dB | −0.04 % | 13 |
| Innsbruck, 100 km | 250 m | 3.3 times | 0.42 dB | 0.02 dB | −0.26 % | 3 |

Over a single hour, a faint pass kept by one computation and dropped by the other may change a quiet cell by tens of
decibels. The sizes, the distances and the 200 m were chosen by us, on such measures at these two airports: one on a
plain, one among mountains.

## 13. Precision, graphics card and duration

**The precision.** The sound on the ground (section 8) is computed with some seven digits (32 bits), its logarithms,
exponentials and arctangents too (`src/math.rs`). It was compared with the same made with fifteen, on two million places
and segments drawn at random, half of them steep. Of 10 000 levels, 9 999 are within 0.0001 dB, and the worst found is
0.0006 dB away; of 1 000 energies, 999 are within 0.0005 dB. An energy may be further away, by some hundredths of a dB,
where the segment is heard far off its line: it weighs nothing in a pass. A pass that comes within a rounding of a
threshold, 30 dB(A) or a level of the counts, may fall on its other side.

The place of a cell is counted from the first end of the segment, along its row from the first column of the map: right
to a centimetre, whatever the cells computed.

**The graphics card.** Where the computer has one that can, it computes the sound, by OpenCL (`src/exposure/gpu.cl`),
unless `--cpu` is given: the same operations in the same order, each rounded alone to the nearest, so that the result
has the same bits, and nothing in it tells the card.

Of several cards, it takes the fastest among those that round so and where the map fits: each is timed on a small work,
always the same, which also gives the time announced. The processor computes the sound instead where there is none, or
where the card taken does not give the bits of the processor for 16 flights that may be heard, spread over the period
and computed both ways at each run; with a card asked for by `--gpu`, the program stops there.

A card that fails later stops it too. So does, at any time and even without `--gpu`, one that does not answer for 60 s,
as may happen after a suspend of the computer: the wait cannot be interrupted. A flight whose energy goes into more than
4 maps is always left to the processor.

**The duration** of the computation of the sound, measured with a GeForce RTX 2080 Ti and a Core i7-6700K (8 threads),
traffic of July 2026; each page is the same to the byte. With `--anp-data both`, a run takes twice that (section 11):

| Place, radius | Cells | Period | Processor | Card |
|---|---|---|---|---|
| Munich, 100 km | 1 000 m | 1 day | 4 s | 1 s |
| Munich, 100 km | 250 m | 1 day | 38 s | 2 s |
| Munich, 100 km | 250 m | 10 days | 6 min | 12 s |
| Munich, 50 km | 100 m | 1 day | 2 min | 7 s |
| Innsbruck, 100 km | 250 m | 1 day | 15 s | 1 s |

That table was measured on Linux. On Windows, a laptop with a Core i7-7500U (4 threads) gave the same page to the byte,
Munich, 1 July 2026, 100 km, 250 m: the sound took 89 s by the processor, 70 s by its Intel HD Graphics 620 and 30 s by
its GeForce 940MX. Not tried with a card of AMD.

**The memory** grows with the cells: some 500 bytes each, up to 850 with `--fast`, and 44 more for each map with
`--anp-data both`. A map is refused when the square that holds it has over 30 million cells, or 18 million with
`--fast`.
