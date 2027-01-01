//! The tracks near the map: cleaned, cut into flights, with the height of each point (`docs/METHOD.md`, section 4).

use std::collections::BTreeMap;

use rayon::prelude::*;

use crate::grid::{Grid, Point as PlanePoint};
use crate::place::LatLon;
use crate::terrain::Terrain;
use crate::time::Hour;
use crate::trace::Point;

pub const FOOT: f64 = 0.3048;
pub const KNOT: f64 = 1852.0 / 3600.0;

/// The bounds beyond which a value is wrong, in feet, metres, knots and feet a minute.
const PRESSURE_ALTITUDE_FT: std::ops::RangeInclusive<f64> = -2_500.0..=60_000.0;
const GEOMETRIC_ALTITUDE_M: std::ops::RangeInclusive<f64> = -1_000.0..=20_000.0;
const GROUND_SPEED_KT: std::ops::RangeInclusive<f64> = 0.0..=1_000.0;
const VERTICAL_RATE_FPM: std::ops::RangeInclusive<f64> = -20_000.0..=20_000.0;

/// Two positions are compatible at up to this speed, in km/s, and this much more, in km.
const SPEED: f64 = 0.35;
const TOLERANCE: f64 = 1.0;
/// To or from the ground, up to this one: 390 kt, chosen by us, where the rules of the air allow 250 kt under 10 000 ft.
const SPEED_TO_GROUND: f64 = 0.2;
/// So are two altitudes at the greatest vertical rate, and this much more, in feet.
const ALTITUDE_TOLERANCE_FT: f64 = 1_000.0;
const PREDECESSORS: usize = 40;

/// A point said on the ground is false if its altitude, or else that of the flight next to it, is this far over the ground, in
/// metres, and more by this rate, in m/s (some 6 000 ft/min), for the time between them. Measured: see `docs/METHOD.md`.
const FLYING_M: f64 = 200.0;
const LEAVING: f64 = 30.0;

/// No aeroplane flies slower over the ground, in knots: a point that says so is that of one on the ground, or its speed is false.
/// Measured: see `docs/METHOD.md`.
const SLOWEST_KT: f64 = 20.0;

/// A longer gap ends a flight.
pub const GAP_MS: i64 = 300_000;

/// A line needs as many points, and leaves out those further from it, in metres.
const LINE_POINTS: i64 = 30;
const LINE_DISTANCE_M: f64 = 40.0;
/// A flight with as many points this far from the lines, in metres, has false positions.
const FALSE_POINTS: usize = 5;
const FALSE_DISTANCE_M: f64 = 600.0;

/// A flight near the map: the points of an aircraft without a long gap nor a change of callsign.
pub struct Flight {
    pub address: u32,
    pub points: Vec<Point>,
}

/// A point of a flight, placed.
#[derive(Clone, Copy, Debug)]
pub struct State {
    pub ms: i64,
    pub at: PlanePoint,
    /// The cell under it; none outside the map.
    pub cell: Option<usize>,
    pub on_ground: bool,
    /// In metres.
    pub pressure_altitude: Option<f64>,
    /// Over the ellipsoid, in metres.
    pub altitude: Option<f64>,
    /// Over the ground of its cell, in metres; outside the map, over its highest ground.
    pub height: Option<f64>,
    /// In m/s.
    pub ground_speed: Option<f64>,
    /// In degrees from the true north.
    pub track: Option<f64>,
}

impl State {
    /// The height over the ground, known over the map only.
    pub fn height_on_map(&self) -> Option<f64> {
        self.height.filter(|_| self.cell.is_some())
    }
}

/// Whether every value of a point is possible, and it has an altitude if it flies.
pub fn is_possible(point: &Point) -> bool {
    let within = |value: Option<f64>, bounds: &std::ops::RangeInclusive<f64>| {
        value.is_none_or(|v| bounds.contains(&v))
    };
    within(point.pressure_altitude.get(), &PRESSURE_ALTITUDE_FT)
        && within(
            point.geometric_altitude.get().map(|feet| feet * FOOT),
            &GEOMETRIC_ALTITUDE_M,
        )
        && within(point.ground_speed.get(), &GROUND_SPEED_KT)
        && within(point.vertical_rate.get(), &VERTICAL_RATE_FPM)
        && (point.on_ground
            || point
                .pressure_altitude
                .get()
                .or(point.geometric_altitude.get())
                .is_some())
}

/// Whether an altitude alone is possible, for the trips.
pub fn is_possible_altitude(feet: f64) -> bool {
    PRESSURE_ALTITUDE_FT.contains(&feet)
}

fn position(point: &Point) -> LatLon {
    LatLon {
        lat: point.lat,
        lon: point.lon,
    }
}

/// Drops the points of a flight said on the ground that its altitudes deny: in cruise, it is at times said for some seconds.
/// Those that follow each other without an altitude of their own stand or fall together: a part of them would make a roll.
/// Both the ground under a point and its geometric altitude, if known, are given in metres.
fn drop_false_ground(
    points: &mut Vec<Point>,
    ground: impl Fn(&Point) -> f64,
    altitude: impl Fn(&Point) -> Option<f64>,
) {
    if !points.iter().any(|point| point.on_ground) {
        return;
    }
    let known = points.iter().filter_map(|p| Some((p.ms, altitude(p)?)));
    let known: Vec<(i64, f64)> = known.collect();
    let is_denied = |point: &Point| {
        let ground = ground(point);
        let agrees = |ms: i64, altitude: f64| {
            let seconds = (ms - point.ms).abs() as f64 / 1000.0;
            altitude - ground <= FLYING_M + LEAVING * seconds
        };
        if let Some(own) = altitude(point) {
            return !agrees(point.ms, own);
        }
        let next = known.partition_point(|(ms, _)| *ms < point.ms);
        let around = &known[next.saturating_sub(1)..known.len().min(next + 1)];
        around.iter().any(|(ms, altitude)| !agrees(*ms, *altitude))
    };
    let is_kept: Vec<bool> = points
        .chunk_by(|a, b| a.on_ground && b.on_ground)
        .flat_map(|run| {
            let denied: Vec<bool> = run.iter().map(|p| p.on_ground && is_denied(p)).collect();
            let has_own = |point: &Point| altitude(point).is_some();
            let is_false = run
                .iter()
                .zip(&denied)
                .any(|(p, denied)| *denied && !has_own(p));
            let kept = |(p, denied): (&Point, bool)| !denied && (has_own(p) || !is_false);
            run.iter().zip(denied).map(kept).collect::<Vec<_>>()
        })
        .collect();
    let mut is_kept = is_kept.into_iter();
    points.retain(|_| is_kept.next() == Some(true));
}

/// Drops the points of a flight that are too slow to fly, but the first one after the ground if it repeats the last speed there
/// and a point that flies follows: another is given to it (`refresh_speeds`). Else the aircraft is parked.
fn drop_too_slow(points: &mut Vec<Point>) {
    let is_slow = |point: &Point| {
        let speed = point.ground_speed.get();
        !point.on_ground && speed.is_some_and(|speed| speed < SLOWEST_KT)
    };
    let takes_off = |i: usize| {
        let stale = points[i].ground_speed;
        let mut after = points[i..].iter();
        let next = after.find(|point| point.on_ground || point.ground_speed != stale);
        i > 0
            && points[i - 1].on_ground
            && points[i - 1].ground_speed == stale
            && next.is_some_and(|point| !point.on_ground && !is_slow(point))
    };
    let kept: Vec<bool> = (0..points.len())
        .map(|i| !is_slow(&points[i]) || takes_off(i))
        .collect();
    let mut kept = kept.into_iter();
    points.retain(|_| kept.next() == Some(true));
}

/// The longest sequence of compatible positions of an aircraft, in the order of time.
fn longest_path(points: &[Point]) -> Vec<Point> {
    let compatible = |a: &Point, b: &Point| {
        let seconds = (b.ms - a.ms) as f64 / 1000.0;
        let speed = if a.on_ground || b.on_ground {
            SPEED_TO_GROUND
        } else {
            SPEED
        };
        let climbs = VERTICAL_RATE_FPM.end() / 60.0 * seconds + ALTITUDE_TOLERANCE_FT;
        position(a).distance_km(position(b)) <= speed * seconds + TOLERANCE
            && [
                a.pressure_altitude.get().zip(b.pressure_altitude.get()),
                a.geometric_altitude.get().zip(b.geometric_altitude.get()),
            ]
            .into_iter()
            .flatten()
            .all(|(a, b)| (a - b).abs() <= climbs)
    };
    let mut lengths = vec![1usize; points.len()];
    let mut before = vec![None; points.len()];
    let mut end = 0;
    for i in 0..points.len() {
        for j in (i.saturating_sub(PREDECESSORS)..i).rev() {
            if lengths[j] + 1 > lengths[i] && compatible(&points[j], &points[i]) {
                (lengths[i], before[i]) = (lengths[j] + 1, Some(j));
            }
        }
        if lengths[i] > lengths[end] {
            end = i;
        }
    }
    let mut path: Vec<Point> =
        std::iter::successors((!points.is_empty()).then_some(end), |&i| before[i])
            .map(|i| points[i])
            .collect();
    path.reverse();
    path
}

/// Cuts the points of an aircraft into flights: where it is silent for long, and where its callsign changes, unless it has not
/// been on the ground since the last one: some light aircraft send two in turn.
fn cut(address: u32, points: Vec<Point>) -> Vec<Flight> {
    let mut flights: Vec<Flight> = Vec::new();
    let mut callsign = 0;
    let mut landed = false;
    for point in points {
        landed |= point.on_ground;
        let goes_on = flights
            .last()
            .and_then(|flight| flight.points.last())
            .is_some_and(|last| {
                let same = callsign == 0 || point.callsign == 0 || callsign == point.callsign;
                (same || !landed) && point.ms - last.ms <= GAP_MS
            });
        if !goes_on {
            flights.push(Flight {
                address,
                points: Vec::new(),
            });
            callsign = 0;
        }
        if point.callsign != 0 {
            callsign = point.callsign;
            landed = point.on_ground;
        }
        flights.last_mut().unwrap().points.push(point);
    }
    flights
}

/// The flights of the aircraft near the map, the lines that give the altitudes missing, and the number of flights left out
/// for their false positions.
pub fn clean(
    near: BTreeMap<u32, Vec<Point>>,
    grid: &Grid,
    terrain: &Terrain,
) -> (Vec<Flight>, Lines, usize) {
    let ground = |point: &Point| terrain.under(grid.cell_at(grid.plane.project(position(point))));
    let near: Vec<(u32, Vec<Point>)> = near.into_iter().collect();
    let of_aircraft = |(address, mut points): (u32, Vec<Point>)| {
        points.sort_by_key(|point| point.ms);
        points.dedup_by_key(|point| point.ms);
        // Between two long gaps, so that a run of wrong points costs no more than what is around it.
        let parts = points.chunk_by(|a, b| b.ms - a.ms <= GAP_MS);
        cut(address, parts.flat_map(longest_path).collect())
    };
    let mut flights: Vec<Flight> = near.into_par_iter().flat_map_iter(of_aircraft).collect();
    let lines = Lines::fit(&flights, grid);
    let all = flights.len();
    flights = flights
        .into_par_iter()
        .filter(|flight| !lines.is_false(flight))
        .collect();
    let left_out = all - flights.len();
    let lines = Lines::fit(&flights, grid);
    // Last, for the lines tell the altitudes that the points lack; they are fitted on the points in flight alone.
    let without_false_ground = |mut flight: Flight| {
        drop_false_ground(&mut flight.points, ground, |point| lines.altitude(point));
        drop_too_slow(&mut flight.points);
        cut(flight.address, flight.points)
    };
    flights = flights
        .into_par_iter()
        .flat_map_iter(without_false_ground)
        .collect();
    (flights, lines, left_out)
}

/// The difference between the geometric and the pressure altitude, which the weather makes: for each hour,
/// a + b × pressure altitude, in feet.
pub struct Lines(BTreeMap<Hour, (f64, f64)>);

/// The sums of a least squares fit, on whole feet: no order of the points changes them.
#[derive(Clone, Copy, Default)]
struct Sums {
    n: i64,
    x: i64,
    y: i64,
    xx: i128,
    xy: i128,
}

impl Sums {
    fn add(self, other: Self) -> Self {
        Self {
            n: self.n + other.n,
            x: self.x + other.x,
            y: self.y + other.y,
            xx: self.xx + other.xx,
            xy: self.xy + other.xy,
        }
    }

    fn line(self) -> Option<(f64, f64)> {
        let (n, x, y) = (i128::from(self.n), i128::from(self.x), i128::from(self.y));
        let d = n * self.xx - x * x;
        let divided = |a: i128| a as f64 / d as f64;
        (self.n >= LINE_POINTS && d != 0).then(|| {
            (
                divided(self.xx * y - x * self.xy),
                divided(n * self.xy - x * y),
            )
        })
    }
}

/// The pressure altitude of a point in flight and what the geometric one has more, in feet, if it has both.
fn altitudes(point: &Point) -> Option<(f64, f64)> {
    let pressure = point.pressure_altitude.get().filter(|_| !point.on_ground)?;
    Some((pressure, point.geometric_altitude.get()? - pressure))
}

fn distance_m((a, b): (f64, f64), (x, y): (f64, f64)) -> f64 {
    (y - a - b * x).abs() * FOOT
}

impl Lines {
    /// Three fits on the points in flight over the map, each leaving out what is far from the one before.
    fn fit(flights: &[Flight], grid: &Grid) -> Self {
        let mut lines: Option<BTreeMap<Hour, (f64, f64)>> = None;
        let over_the_map =
            |point: &Point| grid.cell_at(grid.plane.project(position(point))).is_some();
        // By flight, then by point: the fits ask it again.
        let over_the_map: Vec<Vec<bool>> = flights
            .par_iter()
            .map(|flight| flight.points.iter().map(over_the_map).collect())
            .collect();
        for _ in 0..3 {
            type Of<'a> = (&'a Flight, &'a Vec<bool>);
            let of_flight = |mut hours: BTreeMap<Hour, Sums>, (flight, is_over): Of| {
                for (point, is_over) in flight.points.iter().zip(is_over) {
                    let Some((x, y)) = altitudes(point) else {
                        continue;
                    };
                    let hour = Hour::of(point.ms);
                    let kept = lines.as_ref().is_none_or(|lines| {
                        lines
                            .get(&hour)
                            .is_some_and(|line| distance_m(*line, (x, y)) <= LINE_DISTANCE_M)
                    });
                    if kept && *is_over {
                        let (x, y) = (x.round() as i64, y.round() as i64);
                        let one = Sums {
                            n: 1,
                            x,
                            y,
                            xx: i128::from(x * x),
                            xy: i128::from(x * y),
                        };
                        let sums = hours.entry(hour).or_default();
                        *sums = sums.add(one);
                    }
                }
                hours
            };
            let added = |mut a: BTreeMap<Hour, Sums>, b: BTreeMap<Hour, Sums>| {
                for (hour, sums) in b {
                    let into = a.entry(hour).or_default();
                    *into = into.add(sums);
                }
                a
            };
            let hours = flights
                .par_iter()
                .zip(&over_the_map)
                .fold(BTreeMap::new, of_flight)
                .reduce(BTreeMap::new, added);
            lines = Some(
                hours
                    .into_iter()
                    .filter_map(|(hour, sums)| Some((hour, sums.line()?)))
                    .collect(),
            );
        }
        Self(lines.unwrap_or_default())
    }

    fn is_false(&self, flight: &Flight) -> bool {
        let far = |point: &&Point| {
            let line = self.0.get(&Hour::of(point.ms));
            line.zip(altitudes(point))
                .is_some_and(|(line, xy)| distance_m(*line, xy) > FALSE_DISTANCE_M)
        };
        flight.points.iter().filter(far).count() >= FALSE_POINTS
    }

    /// The geometric altitude of a point, in metres: its own, or that of the line of the hour, or of the nearest hour.
    fn altitude(&self, point: &Point) -> Option<f64> {
        if let Some(own) = point.geometric_altitude.get() {
            return Some(own * FOOT);
        }
        let pressure = point.pressure_altitude.get()?;
        let hour = Hour::of(point.ms);
        let (before, after) = (
            self.0.range(..=hour).next_back(),
            self.0.range(hour..).next(),
        );
        let nearest = [before, after]
            .into_iter()
            .flatten()
            .min_by_key(|(at, _)| (at.0 - hour.0).abs());
        nearest.map(|(_, (a, b))| (pressure + a + b * pressure) * FOOT)
    }
}

impl Flight {
    pub fn states(&self, grid: &Grid, terrain: &Terrain, lines: &Lines) -> Vec<State> {
        let state = |point: &Point| {
            let at = grid.plane.project(position(point));
            let cell = grid.cell_at(at);
            let altitude = lines.altitude(point).filter(|_| !point.on_ground);
            let ground = terrain.under(cell);
            State {
                ms: point.ms,
                at,
                cell,
                on_ground: point.on_ground,
                pressure_altitude: point.pressure_altitude.get().map(|feet| feet * FOOT),
                altitude,
                height: altitude.map(|altitude| altitude - ground),
                ground_speed: point.ground_speed.get().map(|knots| knots * KNOT),
                track: point.track.get(),
            }
        };
        let mut states: Vec<State> = self.points.iter().map(state).collect();
        refresh_speeds(&mut states);
        states
    }
}

/// Gives the points in flight that still repeat the last speed on the ground the first other one after them. Measured at
/// Minneapolis, Munich and Paris: so does the first point of half of the take-offs, 11 to 41 kt too slow (median).
fn refresh_speeds(states: &mut [State]) {
    for first in 1..states.len() {
        let stale = states[first - 1].ground_speed;
        let repeats = |state: &State| !state.on_ground && state.ground_speed == stale;
        if stale.is_none() || !states[first - 1].on_ground || !repeats(&states[first]) {
            continue;
        }
        let count = states[first..].iter().take_while(|s| repeats(s)).count();
        let speed = states
            .get(first + count)
            .and_then(|state| state.ground_speed);
        for state in &mut states[first..first + count] {
            state.ground_speed = speed;
        }
    }
}

// Rates

/// The points a rate is made from: those within 15 s, or as far as it takes, up to 90 s, to have 3 over 10 s.
const HALF_WINDOW_MS: i64 = 15_000;
const WIDEST_MS: i64 = 90_000;
const SPAN_MS: i64 = 10_000;
const WINDOW_POINTS: usize = 3;

/// The points around `at` that have a value, in flight but for itself, in the order of time.
pub fn window<T>(
    states: &[State],
    at: usize,
    value: impl Fn(&State) -> Option<T>,
) -> Option<Vec<(f64, T)>> {
    let centre = states[at].ms;
    let within = |reach: i64| -> Vec<(i64, T)> {
        let first = states[..at].partition_point(|state| centre - state.ms > reach);
        let last = at + states[at..].partition_point(|state| state.ms - centre <= reach);
        (first..last)
            .filter(|i| *i == at || !states[*i].on_ground)
            .filter_map(|i| Some((states[i].ms - centre, value(&states[i])?)))
            .collect()
    };
    let is_enough = |points: &Vec<(i64, T)>| {
        points.len() >= WINDOW_POINTS && points[points.len() - 1].0 - points[0].0 >= SPAN_MS
    };
    // The narrowest is enough for most.
    let found = Some(within(HALF_WINDOW_MS)).filter(is_enough).or_else(|| {
        let widest = within(WIDEST_MS);
        let mut distances: Vec<i64> = widest.iter().map(|(ms, _)| ms.abs()).collect();
        distances.retain(|distance| *distance > HALF_WINDOW_MS);
        distances.sort_unstable();
        distances.into_iter().map(within).find(is_enough)
    })?;
    let point = |(ms, value)| (ms as f64 / 1000.0, value);
    Some(found.into_iter().map(point).collect())
}

/// The vertical rate of a point in flight, in m/s: the median of the slopes of the pressure altitude around it.
pub fn vertical_rate(states: &[State], at: usize) -> Option<f64> {
    let points = window(states, at, |state| state.pressure_altitude)?;
    let mut slopes = Vec::with_capacity(points.len() * points.len() / 2);
    for (i, a) in points.iter().enumerate() {
        slopes.extend(points[i + 1..].iter().map(|b| (b.1 - a.1) / (b.0 - a.0)));
    }
    Some(median(&mut slopes))
}

/// How fast a quantity changes around a point, each second, by least squares.
pub fn slope(points: &[(f64, f64)]) -> f64 {
    let mean =
        |of: fn(&(f64, f64)) -> f64| points.iter().map(of).sum::<f64>() / points.len() as f64;
    let (t, v) = (mean(|p| p.0), mean(|p| p.1));
    let across: f64 = points.iter().map(|p| (p.0 - t) * (p.1 - v)).sum();
    across / points.iter().map(|p| (p.0 - t) * (p.0 - t)).sum::<f64>()
}

/// How fast an aircraft turns, in degrees a second, to the right.
pub fn turn(states: &[State], at: usize) -> Option<f64> {
    let mut points = window(states, at, |state| state.track)?;
    for i in 1..points.len() {
        let step = points[i].1 - points[i - 1].1;
        points[i].1 -= 360.0 * (step / 360.0).round();
    }
    Some(slope(&points))
}

/// The middle of some values, at least one, whose order it changes.
pub fn median(values: &mut [f64]) -> f64 {
    let half = values.len() / 2;
    let odd = values.len() % 2 == 1;
    let (lower, middle, _) = values.select_nth_unstable_by(half, f64::total_cmp);
    if odd {
        *middle
    } else {
        (lower.iter().copied().fold(f64::MIN, f64::max) + *middle) / 2.0
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::trace::Reading;

    pub fn point(seconds: i64, lon: f64, feet: f64) -> Point {
        Point {
            ms: seconds * 1000,
            lat: 48.0,
            lon,
            on_ground: false,
            pressure_altitude: Some(feet as f32).into(),
            geometric_altitude: Reading::NONE,
            ground_speed: Some(200.0).into(),
            track: Some(90.0).into(),
            vertical_rate: Reading::NONE,
            callsign: 0,
        }
    }

    #[test]
    fn a_position_far_from_the_path_is_left_out() {
        let mut points: Vec<Point> = (0..20)
            .map(|i| point(i * 5, 11.0 + 0.01 * i as f64, 3000.0))
            .collect();
        points[7].lat = 49.0;
        let path = longest_path(&points);
        assert_eq!(path.len(), 19);
        assert!(path.iter().all(|p| p.lat == 48.0));
        // 111 km in 350 s: in flight, not to the ground.
        let mut points = vec![point(0, 11.0, 3000.0), point(350, 11.0, 3000.0)];
        points[1].lat = 49.0;
        assert_eq!(longest_path(&points).len(), 2);
        points[1].on_ground = true;
        assert_eq!(longest_path(&points).len(), 1);
        assert!(longest_path(&[]).is_empty());
    }

    #[test]
    fn an_altitude_that_jumps_is_left_out() {
        let mut points: Vec<Point> = (0..20)
            .map(|i| point(i * 5, 11.0, 9000.0 + 200.0 * i as f64))
            .collect();
        points[7].pressure_altitude = Some(450.0).into();
        let path = longest_path(&points);
        assert_eq!(path.len(), 19);
        assert!(
            path.iter()
                .all(|p| p.pressure_altitude.get().unwrap() >= 9000.0)
        );
        // The geometric altitude alone, as some receivers of satellites send for a second.
        let mut points: Vec<Point> = (0..20)
            .map(|i| Point {
                geometric_altitude: Some(2_500.0).into(),
                ..point(i, 11.0, 2_400.0)
            })
            .collect();
        points[7].geometric_altitude = Some(0.0).into();
        let path = longest_path(&points);
        assert_eq!(path.len(), 19);
        assert!(path.iter().all(|p| p.ms != 7_000));
    }

    #[test]
    fn a_point_is_possible_if_each_of_its_values_is() {
        let good = point(0, 11.0, 3_000.0);
        assert!(is_possible(&good));
        // Each value alone, at its bounds then beyond.
        type Set = fn(&mut Point, f32);
        let values: [(Set, [f32; 2], [f32; 2]); 4] = [
            (
                |p, v| p.pressure_altitude = Some(v).into(),
                [-2_500.0, 60_000.0],
                [-2_600.0, 60_100.0],
            ),
            // -1 000 m and 20 000 m.
            (
                |p, v| p.geometric_altitude = Some(v).into(),
                [-3_280.0, 65_600.0],
                [-3_300.0, 65_700.0],
            ),
            (
                |p, v| p.ground_speed = Some(v).into(),
                [0.0, 1_000.0],
                [-1.0, 1_001.0],
            ),
            (
                |p, v| p.vertical_rate = Some(v).into(),
                [-20_000.0, 20_000.0],
                [-20_100.0, 20_100.0],
            ),
        ];
        for (i, (set, within, beyond)) in values.into_iter().enumerate() {
            for (values, expected) in [(within, true), (beyond, false)] {
                for value in values {
                    let mut point = good;
                    set(&mut point, value);
                    assert_eq!(is_possible(&point), expected, "{i} {value}");
                }
            }
        }
        // In flight, one of the altitudes is needed.
        let mut point = good;
        point.pressure_altitude = Reading::NONE;
        assert!(!is_possible(&point));
        point.on_ground = true;
        assert!(is_possible(&point));
        point.on_ground = false;
        point.geometric_altitude = Some(3_000.0).into();
        assert!(is_possible(&point));
        assert!(is_possible_altitude(60_000.0) && !is_possible_altitude(60_100.0));
    }

    #[test]
    fn two_points_are_compatible_up_to_a_speed_and_a_rate() {
        let both = |seconds: i64, km: f64, feet: f64| {
            let mut points = [
                point(100, 11.0, 3_000.0),
                point(100 + seconds, 11.0, 3_000.0 + feet),
            ];
            points[1].lat += km / 111.19;
            longest_path(&points).len() == 2
        };
        // 0.35 km each second and 1 km more; 20 000 ft each minute and 1 000 ft more.
        assert!(both(1, 1.3, 0.0) && !both(1, 1.4, 0.0));
        assert!(both(10, 4.4, 0.0) && !both(10, 4.6, 0.0));
        assert!(both(30, 0.0, 10_900.0) && !both(30, 0.0, 11_100.0));
    }

    #[test]
    fn of_two_paths_as_long_the_first_is_kept_through_the_nearest_points() {
        let seconds = |points: &[Point]| {
            let path = longest_path(points);
            path.iter().map(|p| p.ms / 1000).collect::<Vec<_>>()
        };
        // The first two deny each other; the third goes with both.
        let points = [
            point(0, 11.0, 1_000.0),
            point(5, 11.0, 9_000.0),
            point(40, 11.0, 5_000.0),
        ];
        assert_eq!(seconds(&points), [5, 40]);
        assert_eq!(seconds(&points[..2]), [0]);
    }

    #[test]
    fn a_wrong_point_and_the_flights_at_false_altitudes_are_left_out() {
        let centre = LatLon {
            lat: 48.0,
            lon: 11.0,
        };
        let grid = Grid::new(centre, 50, 1000);
        // Each second from 10 000 s, with a geometric altitude this many feet over the pressure altitude.
        let flight = |count: i64, more: f64| {
            let points = (0..count).map(|i| {
                let feet = 5_000.0 + 10.0 * i as f64;
                Point {
                    geometric_altitude: Some((feet + more) as f32).into(),
                    ..point(10_000 + i, 11.0, feet)
                }
            });
            points.collect::<Vec<_>>()
        };
        let mut good = flight(400, 0.0);
        good[200].lat = 49.0;
        let near = BTreeMap::from([(1, good), (2, flight(6, 2_300.0)), (3, flight(6, 2_300.0))]);
        let (flights, _, left_out) = clean(near, &grid, &Terrain::flat(&grid));
        assert_eq!(left_out, 2);
        assert_eq!((flights.len(), flights[0].address), (1, 1));
        assert_eq!(flights[0].points.len(), 399);
        assert!(flights[0].points.iter().all(|p| p.lat == 48.0));
    }

    #[test]
    fn a_line_needs_enough_points_at_several_altitudes() {
        let sums = |points: &[(i64, i64)]| {
            let one = |(x, y): &(i64, i64)| Sums {
                n: 1,
                x: *x,
                y: *y,
                xx: i128::from(x * x),
                xy: i128::from(x * y),
            };
            points.iter().map(one).fold(Sums::default(), Sums::add)
        };
        // y = 2 x + 5.
        let points: Vec<(i64, i64)> = (0..30).map(|x| (x, 2 * x + 5)).collect();
        assert_eq!(sums(&points).line(), Some((5.0, 2.0)));
        assert_eq!(
            sums(&points[..10]).add(sums(&points[10..])).line(),
            Some((5.0, 2.0))
        );
        assert_eq!(sums(&points[..29]).line(), None);
        assert_eq!(sums(&[(7, 3); 30]).line(), None);
    }

    #[test]
    fn a_state_has_its_height_over_the_ground_in_flight() {
        let centre = LatLon {
            lat: 48.0,
            lon: 11.0,
        };
        let grid = Grid::new(centre, 50, 1000);
        let mut terrain = Terrain::flat(&grid);
        terrain.ellipsoid.fill(400.0);
        terrain.highest = 700.0;
        let on_ground = Point {
            on_ground: true,
            ..point(0, 11.0, 0.0)
        };
        let points = vec![on_ground, point(5, 11.0, 5_000.0), point(10, 13.0, 5_000.0)];
        let flight = Flight { address: 1, points };
        // The line of the nearest hour, here the one after: 100 ft more; the one before says 900.
        let lines = Lines(BTreeMap::from([
            (Hour(-2), (900.0, 0.0)),
            (Hour(1), (100.0, 0.0)),
        ]));
        let states = flight.states(&grid, &terrain, &lines);
        let altitude = 5_100.0 * FOOT;
        let altitudes: Vec<_> = states.iter().map(|state| state.altitude).collect();
        assert_eq!(altitudes, [None, Some(altitude), Some(altitude)]);
        let heights: Vec<_> = states.iter().map(|state| state.height).collect();
        assert_eq!(
            heights,
            [None, Some(altitude - 400.0), Some(altitude - 700.0)]
        );
        // The last one is outside the map.
        let on_map: Vec<_> = states.iter().map(State::height_on_map).collect();
        assert_eq!(on_map, [None, Some(altitude - 400.0), None]);
        // Hours are counted from 1970: those before serve as well.
        let lines = Lines(BTreeMap::from([
            (Hour(1), (900.0, 0.0)),
            (Hour(4), (100.0, 0.0)),
        ]));
        assert_eq!(
            lines.altitude(&point(3 * 3_600, 11.0, 5_000.0)),
            Some(altitude)
        );
    }

    /// States at these seconds, on the ground or not, with these tracks.
    fn states(points: &[(i64, bool, f64)]) -> Vec<State> {
        let state = |(seconds, on_ground, track): &(i64, bool, f64)| State {
            ms: seconds * 1000,
            at: PlanePoint {
                east: 0.0,
                north: 0.0,
            },
            cell: None,
            on_ground: *on_ground,
            pressure_altitude: None,
            altitude: None,
            height: None,
            ground_speed: None,
            track: Some(*track),
        };
        points.iter().map(state).collect()
    }

    #[test]
    fn the_window_goes_as_far_as_it_takes() {
        // The seconds of the points of the window around the point `at`.
        let window = |points: &[(i64, bool)], at: usize| {
            let points: Vec<_> = points
                .iter()
                .map(|(s, ground)| (*s, *ground, 0.0))
                .collect();
            let found = window(&states(&points), at, |state| state.track)?;
            Some(found.iter().map(|(s, _)| *s as i64).collect::<Vec<_>>())
        };
        let flying = |seconds: &[i64]| seconds.iter().map(|s| (*s, false)).collect::<Vec<_>>();
        // Up to 15 s on both sides, these included.
        let points = flying(&[984, 985, 1_000, 1_015, 1_016]);
        assert_eq!(window(&points, 2), Some(vec![-15, 0, 15]));
        // Three points in less than 10 s are not enough: it goes to the next one, up to 90 s.
        let points = flying(&[1_000, 1_004, 1_009, 1_050, 1_080]);
        assert_eq!(window(&points, 1), Some(vec![-4, 0, 5, 46]));
        assert_eq!(window(&points[..3], 1), None);
        // On the ground, a point serves for itself only.
        let mut points = flying(&[990, 995, 1_000, 1_005, 1_010]);
        points[1].1 = true;
        assert_eq!(window(&points, 2), Some(vec![-10, 0, 5, 10]));
        assert_eq!(window(&points, 1), Some(vec![-5, 0, 5, 10, 15]));
    }

    #[test]
    fn the_turn_is_the_slope_of_the_track_through_the_north() {
        // By least squares: the last point is 3 over the line of the others.
        assert_eq!(slope(&[(1.0, 5.0), (2.0, 7.0), (6.0, 15.0)]), 2.0);
        assert!((slope(&[(0.0, 0.0), (1.0, 1.0), (2.0, 5.0)]) - 2.5).abs() < 1e-12);
        // 2 degrees a second, to the right then to the left.
        for way in [2.0, -2.0_f64] {
            let track = |i: i64| (350.0 * way.signum() + way * 5.0 * i as f64).rem_euclid(360.0);
            let points: Vec<_> = (0..7).map(|i| (1_000 + 5 * i, false, track(i))).collect();
            // From all the points, then from all but the last.
            for at in [3, 2] {
                let rate = turn(&states(&points), at).unwrap();
                assert!((rate - way).abs() < 1e-9, "{way} {at}");
            }
        }
    }

    #[test]
    fn an_aircraft_that_flies_is_not_on_the_ground() {
        // The seconds kept, of points on the ground or in flight, at heights in feet over a ground at 0.
        let kept = |points: &[(i64, bool, Option<f32>)]| {
            let points = points.iter().map(|(seconds, on_ground, height)| Point {
                on_ground: *on_ground,
                pressure_altitude: Reading::NONE,
                geometric_altitude: (*height).into(),
                ..point(*seconds, 11.0, 0.0)
            });
            let mut points: Vec<Point> = points.collect();
            let own = |point: &Point| Some(point.geometric_altitude.get()? * FOOT);
            drop_false_ground(&mut points, |_| 0.0, own);
            points.iter().map(|p| p.ms / 1000).collect::<Vec<_>>()
        };
        let (ground, flight) = (true, false);
        // By its own height.
        assert_eq!(
            kept(&[(0, ground, Some(31_000.0)), (400, ground, Some(600.0))]),
            [400]
        );
        assert_eq!(
            kept(&[(0, flight, Some(1_500.0)), (5, ground, Some(0.0))]),
            [0, 5]
        );
        // By that of the flight before it, or after it: 3 000 ft are left in 24 s.
        let descent = |seconds| [(0, flight, Some(3_000.0)), (seconds, ground, None)];
        assert_eq!(kept(&descent(23)), [0]);
        assert_eq!(kept(&descent(24)), [0, 24]);
        let climb = |seconds| [(0, ground, None), (seconds, flight, Some(3_000.0))];
        assert_eq!(kept(&climb(23)), [23]);
        assert_eq!(kept(&climb(24)), [0, 24]);
        // Only the flight next to it counts, though the first would agree.
        let level = [0, 60].map(|seconds| (seconds, flight, Some(3_000.0)));
        assert_eq!(kept(&[level[0], level[1], (61, ground, None)]), [0, 60]);
        // A point in flight does not fall with those on the ground.
        assert_eq!(
            kept(&[level[0], (1, flight, None), (2, ground, None)]),
            [0, 1]
        );
        // Without a height, nothing is known.
        assert_eq!(kept(&[(0, ground, None), (1, flight, None)]), [0, 1]);
    }

    #[test]
    fn the_speed_of_the_ground_is_not_that_of_the_flight() {
        let speeds = |points: &[(bool, f32)]| {
            let points = points.iter().zip(0..).map(|((on_ground, speed), i)| Point {
                on_ground: *on_ground,
                ground_speed: Some(*speed).into(),
                ..point(i * 5, 11.0, 1500.0)
            });
            let flight = Flight {
                address: 1,
                points: points.collect(),
            };
            let centre = LatLon {
                lat: 48.0,
                lon: 11.0,
            };
            let grid = Grid::new(centre, 50, 1000);
            let states = flight.states(&grid, &Terrain::flat(&grid), &Lines(BTreeMap::new()));
            let knots = |state: &State| state.ground_speed.map(|speed| (speed / KNOT).round());
            states.iter().map(knots).collect::<Vec<_>>()
        };
        let (ground, flight) = (true, false);
        assert_eq!(
            speeds(&[
                (ground, 9.0),
                (flight, 9.0),
                (flight, 9.0),
                (flight, 77.0),
                (flight, 9.0)
            ]),
            [9.0, 77.0, 77.0, 77.0, 9.0].map(Some)
        );
        assert_eq!(
            speeds(&[(ground, 9.0), (flight, 70.0), (flight, 70.0)]),
            [9.0, 70.0, 70.0].map(Some)
        );
        // A bounce at landing.
        assert_eq!(
            speeds(&[(ground, 70.0), (flight, 70.0), (ground, 60.0)]),
            [70.0, 60.0, 60.0].map(Some)
        );
        assert_eq!(speeds(&[(ground, 9.0), (flight, 9.0)]), [Some(9.0), None]);
    }

    #[test]
    fn a_point_in_flight_too_slow_to_fly_is_left_out() {
        let kept = |points: &[(bool, Option<f32>)]| {
            let points = points.iter().zip(0..).map(|((on_ground, speed), i)| Point {
                on_ground: *on_ground,
                ground_speed: (*speed).into(),
                ..point(i, 11.0, 1_500.0)
            });
            let mut points: Vec<Point> = points.collect();
            drop_too_slow(&mut points);
            points.iter().map(|p| p.ms / 1000).collect::<Vec<_>>()
        };
        let (ground, flight) = (true, false);
        // In the middle of a flight, and an aircraft said in flight where it is parked.
        assert_eq!(
            kept(&[(flight, Some(90.0)), (flight, Some(0.7)), (flight, None)]),
            [0, 2]
        );
        assert!(kept(&[(flight, Some(0.7)), (flight, Some(19.9))]).is_empty());
        assert_eq!(kept(&[(flight, Some(20.0))]), [0]);
        // On the ground, every speed is good; so is the one a take-off repeats, once.
        assert_eq!(
            kept(&[
                (ground, Some(5.0)),
                (flight, Some(5.0)),
                (flight, Some(5.0)),
                (flight, Some(70.0)),
                (flight, Some(5.0)),
            ]),
            [0, 1, 3]
        );
        // Another speed than that on the ground is not repeated: it is too slow.
        let other = [
            (ground, Some(5.0)),
            (flight, Some(7.0)),
            (flight, Some(70.0)),
        ];
        assert_eq!(kept(&other), [0, 2]);
        // But not that of an aircraft parked, said in flight by moments.
        let parked = [(ground, Some(0.1)), (flight, Some(0.1))];
        assert_eq!(kept(&parked), [0]);
        assert_eq!(kept(&[parked, parked].concat()), [0, 2]);
        assert_eq!(kept(&[parked[0], parked[1], (flight, Some(0.7))]), [0]);
    }

    #[test]
    fn points_on_the_ground_that_follow_each_other_fall_together() {
        let left = |ground: &[(i64, Option<f32>)]| {
            let mut points: Vec<Point> = ground
                .iter()
                .map(|(seconds, geometric)| Point {
                    on_ground: true,
                    pressure_altitude: Reading::NONE,
                    geometric_altitude: (*geometric).into(),
                    ..point(*seconds, 11.0, 0.0)
                })
                .collect();
            points.push(point(55, 11.0, 6_400.0));
            // In a weather that moves the pressure altitudes by 800 ft.
            let lines = Lines(BTreeMap::from([(Hour(0), (-800.0, 0.0))]));
            drop_false_ground(&mut points, |_| 0.0, |point| lines.altitude(point));
            let seconds = points.iter().map(|point| point.ms / 1000);
            seconds.collect::<Vec<_>>()
        };
        // Alone, the first could have climbed there; the second could not.
        assert_eq!(left(&[(-2, None)]), [-2, 55]);
        assert_eq!(left(&[(-2, None), (40, None)]), [55]);
        // The own altitude of a point decides alone.
        assert_eq!(left(&[(-2, Some(0.0)), (40, None)]), [-2, 55]);
    }

    #[test]
    fn the_ground_is_that_under_the_point() {
        let centre = LatLon {
            lat: 48.0,
            lon: 11.0,
        };
        let grid = Grid::new(centre, 50, 1000);
        let kept = |ground: f64| {
            let mut terrain = Terrain::flat(&grid);
            terrain.ellipsoid.fill(ground);
            let on_ground = Point {
                on_ground: true,
                pressure_altitude: Reading::NONE,
                ..point(0, 11.0, 0.0)
            };
            let in_flight = Point {
                geometric_altitude: Some(3_600.0).into(),
                ..point(5, 11.0, 3_600.0)
            };
            let near = BTreeMap::from([(1, vec![on_ground, in_flight])]);
            clean(near, &grid, &terrain).0[0].points.len()
        };
        // An airport at 1 000 m, then at the sea.
        assert_eq!((kept(1_000.0), kept(0.0)), (2, 1));
    }

    #[test]
    fn a_run_of_wrong_altitudes_costs_no_more_than_its_flight() {
        let centre = LatLon {
            lat: 48.0,
            lon: 11.0,
        };
        let grid = Grid::new(centre, 50, 1000);
        // Three flights of 200 points, an hour apart; in the second, 60 points at a wrong altitude.
        let points = (0..600).map(|i| {
            let is_wrong = (250..310).contains(&i);
            let feet = if is_wrong { 1_000.0 } else { 35_000.0 };
            point(i / 200 * 3_600 + i % 200, 11.0, feet)
        });
        let near = BTreeMap::from([(1, points.collect())]);
        let (flights, ..) = clean(near, &grid, &Terrain::flat(&grid));
        let kept: Vec<usize> = flights.iter().map(|flight| flight.points.len()).collect();
        assert_eq!((kept[0], kept[kept.len() - 1]), (200, 200));
        assert!(kept.iter().sum::<usize>() >= 490, "{kept:?}");
    }

    #[test]
    fn a_gap_or_another_callsign_cuts() {
        let mut points: Vec<Point> = [0, 100, 400, 701, 800, 900, 1000]
            .map(|s| point(s, 11.0, 3000.0))
            .to_vec();
        (points[4].callsign, points[5].callsign, points[6].callsign) = (5, 0, 6);
        let lengths = |points: &[Point]| -> Vec<usize> {
            let flights = cut(1, points.to_vec());
            flights.iter().map(|flight| flight.points.len()).collect()
        };
        // In flight, two callsigns in turn are those of one flight.
        assert_eq!(lengths(&points), [3, 4]);
        points[5].on_ground = true;
        assert_eq!(lengths(&points), [3, 3, 1]);
        // What was before the last callsign does not count.
        (points[3].on_ground, points[5].on_ground) = (true, false);
        assert_eq!(lengths(&points), [3, 4]);
    }

    #[test]
    fn the_line_of_an_hour_gives_the_altitudes_missing_and_shows_the_false_ones() {
        let grid = Grid::new(
            LatLon {
                lat: 48.0,
                lon: 11.0,
            },
            50,
            1000,
        );
        // Geometric = pressure + 100 + 0.04 × pressure, but for one far point, which the fits leave out.
        let mut points: Vec<Point> = (0..60)
            .map(|i| point(i, 11.0, 1000.0 + 100.0 * i as f64))
            .collect();
        for p in &mut points {
            let x = p.pressure_altitude.get().unwrap();
            p.geometric_altitude = Some((x + 100.0 + 0.04 * x) as f32).into();
        }
        points[30].geometric_altitude = Some(9000.0).into();
        let mut flights = vec![Flight {
            address: 1,
            points: points.clone(),
        }];
        let lines = Lines::fit(&flights, &grid);
        let missing = point(3, 11.0, 5000.0);
        assert!(
            (lines.altitude(&missing).unwrap() - 5300.0 * FOOT).abs() < 0.1,
            "{:?}",
            lines.altitude(&missing)
        );
        // Another hour has no line, and borrows it.
        assert!(lines.altitude(&point(10_000, 11.0, 5000.0)).is_some());
        assert!(!lines.is_false(&flights[0]));
        for p in &mut flights[0].points[..5] {
            p.geometric_altitude = Some(9000.0).into();
        }
        assert!(lines.is_false(&flights[0]));
    }

    #[test]
    fn the_vertical_rate_is_the_median_slope() {
        let grid = Grid::new(
            LatLon {
                lat: 48.0,
                lon: 11.0,
            },
            50,
            1000,
        );
        let climb = |step: i64| {
            let points = (0..40)
                .map(|i| point(i * step, 11.0, 1000.0 + 10.0 * (i * step) as f64))
                .collect();
            let flight = Flight { address: 1, points };
            let terrain = Terrain::flat(&grid);
            flight.states(&grid, &terrain, &Lines(BTreeMap::new()))
        };
        for step in [1, 5, 20, 45] {
            assert!((vertical_rate(&climb(step), 20).unwrap() - 10.0 * FOOT).abs() < 1e-9);
        }
        // Points 91 s apart are too few.
        assert!(vertical_rate(&climb(91), 20).is_none());
        assert_eq!(
            (
                median(&mut [3.0, 1.0, 2.0]),
                median(&mut [4.0, 1.0, 2.0, 3.0])
            ),
            (2.0, 2.5)
        );
        assert_eq!(median(&mut [5.0, 1.0, 2.0, 4.0, 3.0]), 3.0);
        assert_eq!(median(&mut [2.0, 1.0]), 1.5);
    }
}
