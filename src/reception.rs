//! How well the aircraft are received over the map, drawn from the tracks themselves (`docs/METHOD.md`, section 9).

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;

use crate::grid::{Grid, Point};
use crate::terrain::Terrain;
use crate::time::Period;
use crate::tracks::{Flight, GAP_MS, Lines, State};

/// Every value here is a choice of the project; the shares come from a measure at 11 airports (`docs/METHOD.md`).
/// The flights are counted within this distance of points this far apart, in metres.
const REACH_M: f64 = 10_000.0;
const STEP_M: f64 = 5_000.0;
/// Under this height, in metres, an aircraft is received near the ground: the end of its flight can be told
/// (`movements.rs`). Above the other, it is no longer landing nor taking off.
const LOW_M: f64 = 300.0;
const HIGH_M: f64 = 3_000.0;
/// It takes off or lands if it is as much higher in altitude, in metres, within `GAP_MS` of the end of what was received. Not
/// over the ground: the relief under a level flight would count as a climb.
const CLIMB_M: f64 = 150.0;
/// A longer silence is a hole, up to the time an aircraft may take to land and leave again. Slower than this between its two
/// ends, in m/s, it may have landed.
const SILENCE_MS: i64 = 120_000;
const LONGEST_MS: i64 = 1_200_000;
const FLYING: f64 = 50.0;
/// With fewer flights, nothing is told.
const FEWEST: f64 = 5.0;
/// The shares of the flights lost from which the reception is fair, then poor.
const FAIR: f64 = 0.3;
const POOR: f64 = 0.5;

/// The reception over a cell, as `page.js` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reception {
    Unknown,
    Good,
    /// A part of the flights are lost near the ground.
    Fair,
    /// Half of them or more are.
    Poor,
    /// Half or more are lost in altitude.
    PoorAloft,
}

/// The flights received and those lost, around a point: near the ground, then in altitude.
#[derive(Clone, Copy, Default)]
struct Counts([f64; 4]);
const LOW: usize = 0;
const LOW_LOST: usize = 1;
const HIGH: usize = 2;
const HIGH_LOST: usize = 3;

impl Counts {
    fn reception(self) -> Reception {
        let share = |heard: usize, lost: usize| {
            let all = self.0[heard] + self.0[lost];
            (all >= FEWEST).then(|| self.0[lost] / all)
        };
        if share(HIGH, HIGH_LOST).is_some_and(|share| share >= POOR) {
            return Reception::PoorAloft;
        }
        match share(LOW, LOW_LOST) {
            None => Reception::Unknown,
            Some(share) if share >= POOR => Reception::Poor,
            Some(share) if share >= FAIR => Reception::Fair,
            Some(_) => Reception::Good,
        }
    }
}

/// The points where the flights are counted.
struct Lattice {
    origin: Point,
    columns: usize,
    rows: usize,
}

impl Lattice {
    fn over(grid: &Grid) -> Self {
        let count = |cells: usize| (cells as f64 * grid.side / STEP_M).ceil() as usize + 1;
        Self {
            origin: grid.origin,
            columns: count(grid.columns),
            rows: count(grid.rows),
        }
    }

    /// A place, in steps from the first point.
    fn steps_to(&self, at: Point) -> (f64, f64) {
        (
            (at.east - self.origin.east) / STEP_M,
            (at.north - self.origin.north) / STEP_M,
        )
    }

    /// The points within reach of a place.
    fn around(&self, at: Point) -> impl Iterator<Item = usize> {
        let (x, y) = self.steps_to(at);
        let reach = REACH_M / STEP_M;
        let within = move |middle: f64, count: usize| {
            let first = (middle - reach).ceil().max(0.0) as usize;
            first..((middle + reach).floor() + 1.0).clamp(0.0, count as f64) as usize
        };
        let columns = self.columns;
        within(y, self.rows).flat_map(move |row| {
            within(x, columns)
                .filter(move |column| {
                    let (dx, dy) = (*column as f64 - x, row as f64 - y);
                    dx * dx + dy * dy <= reach * reach
                })
                .map(move |column| row * columns + column)
        })
    }

    /// The counts at a place of the map, linear between the four points around it.
    fn at(&self, counts: &[Counts], at: Point) -> Counts {
        let (x, y) = self.steps_to(at);
        let first = y as usize * self.columns + x as usize;
        // Written so that equal counts stay equal: a rounding would put a cell on the other side of a threshold.
        let between = |a: f64, b: f64, share: f64| a + share * (b - a);
        Counts(std::array::from_fn(|kind| {
            let along = |k: usize| between(counts[k].0[kind], counts[k + 1].0[kind], x.fract());
            between(along(first), along(first + self.columns), y.fract())
        }))
    }
}

/// The reception over each cell of the grid, over the whole period.
pub fn of(
    flights: &[Flight],
    grid: &Grid,
    terrain: &Terrain,
    lines: &Lines,
    period: Period,
) -> Vec<Reception> {
    let mut by_aircraft: BTreeMap<u32, Vec<&Flight>> = BTreeMap::new();
    for flight in flights {
        by_aircraft.entry(flight.address).or_default().push(flight);
    }
    let lattice = Lattice::over(grid);
    let bounds = (period.first.0 * 3_600_000, (period.last.0 + 1) * 3_600_000);
    let empty = || vec![Counts::default(); lattice.columns * lattice.rows];
    let of_aircraft = |mut counts: Vec<Counts>, mut flights: Vec<&Flight>| {
        flights.sort_by_key(|flight| flight.points[0].ms);
        let states = flights
            .iter()
            .map(|flight| flight.states(grid, terrain, lines));
        let states: Vec<Vec<State>> = states.collect();
        for i in 0..states.len() {
            let before = i.checked_sub(1).and_then(|i| states[i].last());
            let after = states.get(i + 1).map(|states| &states[0]);
            for (kind, points) in evidence(&states[i], before, after, bounds, grid, &lattice)
                .into_iter()
                .enumerate()
            {
                for point in points {
                    counts[point].0[kind] += 1.0;
                }
            }
        }
        counts
    };
    let added = |mut a: Vec<Counts>, b: Vec<Counts>| {
        for (a, b) in a.iter_mut().zip(b) {
            for (a, b) in a.0.iter_mut().zip(b.0) {
                *a += b;
            }
        }
        a
    };
    let aircraft: Vec<Vec<&Flight>> = by_aircraft.into_values().collect();
    let counts = aircraft
        .into_par_iter()
        .fold(empty, of_aircraft)
        .reduce(empty, added);
    (0..grid.len())
        .into_par_iter()
        .map(|cell| lattice.at(&counts, grid.centre_of(cell)).reception())
        .collect()
}

/// The points of the lattice where a flight counts, in the order of `Counts`: received or lost, not both. The flights of the
/// same aircraft before and after it tell a silence from an end.
fn evidence(
    states: &[State],
    before: Option<&State>,
    after: Option<&State>,
    (start, end): (i64, i64),
    grid: &Grid,
    lattice: &Lattice,
) -> [BTreeSet<usize>; 4] {
    let mut found: [BTreeSet<usize>; 4] = Default::default();
    let is_high = |state: &State| state.height_on_map().is_some_and(|height| height >= HIGH_M);
    // An aircraft heard on the ground alone may have been lost on its way there.
    let flies = states.iter().any(|state| !state.on_ground);
    for state in states.iter().filter(|_| flies) {
        if state.cell.is_some() && (state.on_ground || state.height.is_some_and(|h| h <= LOW_M)) {
            found[LOW].extend(lattice.around(state.at));
        }
    }
    // In altitude, along the way between two points.
    for (a, b) in states.iter().zip(states[1..].iter().chain(after)) {
        let (distance, ms) = (a.at.distance(b.at), b.ms - a.ms);
        if !is_high(a) || !is_high(b) || ms > LONGEST_MS {
            continue;
        }
        let kind = if ms <= SILENCE_MS {
            HIGH
        } else if distance >= FLYING * ms as f64 / 1000.0 {
            HIGH_LOST
        } else {
            continue;
        };
        let steps = (distance / STEP_M).ceil().max(1.0);
        for step in 0..=steps as usize {
            let share = step as f64 / steps;
            let at = Point {
                east: a.at.east + share * (b.at.east - a.at.east),
                north: a.at.north + share * (b.at.north - a.at.north),
            };
            if grid.cell_at(at).is_some() {
                found[kind].extend(lattice.around(at));
            }
        }
    }
    let (first, last) = (&states[0], &states[states.len() - 1]);
    let is_first = first.ms - before.map_or(start, |state| state.ms) > GAP_MS;
    let is_last = after.map_or(end, |state| state.ms) - last.ms > GAP_MS;
    for (state, is_end) in [(first, is_first), (last, is_last)] {
        let Some(height) = state.height_on_map().filter(|_| is_end) else {
            continue;
        };
        let comes_or_goes = || {
            let near = states.iter().filter(|s| (s.ms - state.ms).abs() <= GAP_MS);
            near.filter_map(|s| Some(s.altitude? - state.altitude?))
                .any(|climb| climb >= CLIMB_M)
        };
        if height > LOW_M && height < HIGH_M && comes_or_goes() {
            found[LOW_LOST].extend(lattice.around(state.at));
        }
    }
    let [low, low_lost, high, high_lost] = found;
    [&low - &low_lost, low_lost, &high - &high_lost, high_lost]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::LatLon;

    const START: i64 = 1_000_000_000;

    fn grid() -> Grid {
        let at = LatLon {
            lat: 48.0,
            lon: 9.0,
        };
        Grid::new(at, 50, 1000)
    }

    /// A flight from west to east through the centre, at 100 m/s: seconds, and heights in metres.
    fn flight(grid: &Grid, points: &[(i64, f64)]) -> Vec<State> {
        let state = |&(seconds, height): &(i64, f64)| {
            let at = grid.centre.moved((1.0, 0.0), seconds as f64 * 100.0);
            State {
                ms: START + seconds * 1000,
                at,
                cell: grid.cell_at(at),
                on_ground: false,
                pressure_altitude: Some(height),
                altitude: Some(height),
                height: Some(height),
                ground_speed: Some(100.0),
                track: Some(90.0),
            }
        };
        points.iter().map(state).collect()
    }

    /// The kinds of evidence that a flight leaves around the centre.
    fn kinds(states: &[State], after: Option<&State>, bounds: (i64, i64)) -> [bool; 4] {
        let grid = grid();
        let lattice = Lattice::over(&grid);
        let centre: Vec<usize> = lattice.around(grid.centre).collect();
        evidence(states, None, after, bounds, &grid, &lattice)
            .map(|points| points.iter().any(|point| centre.contains(point)))
    }

    const LONG: (i64, i64) = (0, 2 * START);

    #[test]
    fn a_descent_that_stops_in_the_air_is_lost() {
        let grid = grid();
        let descent = |last: f64| {
            let down = |i: i64| (i * 10 - 200, last + 5.0 * (200 - i * 10) as f64);
            flight(&grid, &(0..=20).map(down).collect::<Vec<_>>())
        };
        assert_eq!(
            kinds(&descent(700.0), None, LONG),
            [false, true, false, false]
        );
        assert_eq!(
            kinds(&descent(200.0), None, LONG),
            [true, false, false, false]
        );
        // The period ends, or the aircraft is still received under another callsign.
        let ended = (0, START + 60_000);
        assert_eq!(kinds(&descent(700.0), None, ended), [false; 4]);
        let next = flight(&grid, &[(20, 650.0)]);
        assert_eq!(kinds(&descent(700.0), Some(&next[0]), LONG), [false; 4]);
        // Then heard on the ground alone: that piece tells nothing.
        let mut parked = flight(&grid, &[(0, 0.0)]);
        parked[0].on_ground = true;
        assert_eq!(kinds(&parked, None, LONG), [false; 4]);
        // Level, it neither takes off nor lands.
        let level = flight(&grid, &[(-20, 700.0), (-10, 700.0), (0, 700.0)]);
        assert_eq!(kinds(&level, None, LONG), [false; 4]);
        // Whatever the relief under it.
        let mut valley = level;
        valley[0].height = Some(900.0);
        assert_eq!(kinds(&valley, None, LONG), [false; 4]);
    }

    #[test]
    fn a_long_silence_in_altitude_is_a_hole() {
        let grid = grid();
        let cruise = |seconds: &[i64]| {
            let points: Vec<_> = seconds.iter().map(|s| (*s, 9000.0)).collect();
            flight(&grid, &points)
        };
        let heard = cruise(&[-90, -30, 30, 90]);
        assert_eq!(kinds(&heard, None, LONG), [false, false, true, false]);
        let hole = cruise(&[-100, 100]);
        assert_eq!(kinds(&hole, None, LONG), [false, false, false, true]);
        // Also between two flights of the aircraft.
        let next = cruise(&[200]);
        let before = cruise(&[-200]);
        assert_eq!(
            kinds(&before, Some(&next[0]), LONG),
            [false, false, false, true]
        );
    }

    #[test]
    fn the_shares_make_the_reception() {
        let of = |counts| Counts(counts).reception();
        assert_eq!(of([4.0, 0.0, 100.0, 0.0]), Reception::Unknown);
        assert_eq!(of([71.0, 29.0, 0.0, 0.0]), Reception::Good);
        assert_eq!(of([70.0, 30.0, 0.0, 0.0]), Reception::Fair);
        assert_eq!(of([0.0, 5.0, 100.0, 0.0]), Reception::Poor);
        assert_eq!(of([100.0, 0.0, 5.0, 5.0]), Reception::PoorAloft);
    }

    #[test]
    fn the_counts_are_linear_between_the_points() {
        let grid = grid();
        let lattice = Lattice::over(&grid);
        let counts: Vec<Counts> = (0..lattice.columns * lattice.rows)
            .map(|i| {
                Counts([
                    (i % lattice.columns) as f64,
                    1.0,
                    (i / lattice.columns) as f64,
                    0.0,
                ])
            })
            .collect();
        for cell in [0, grid.len() / 2, grid.len() - 1] {
            let at = grid.centre_of(cell);
            let found = lattice.at(&counts, at).0;
            assert!((found[0] - (at.east - grid.origin.east) / STEP_M).abs() < 1e-9);
            assert!((found[2] - (at.north - grid.origin.north) / STEP_M).abs() < 1e-9);
            assert!((found[1] - 1.0).abs() < 1e-9);
        }
        // A point of the lattice has all those within two steps.
        let at = lattice.origin.moved((1.0, 1.0), 4.0 * STEP_M);
        assert_eq!(lattice.around(at).count(), 13);
        assert_eq!(lattice.around(lattice.origin).count(), 6);
    }

    /// Points at some seconds, metres to the east and to the north of the centre, and heights.
    fn placed(grid: &Grid, points: &[(i64, f64, f64, f64)]) -> Vec<State> {
        let state = |&(seconds, east, north, height): &(i64, f64, f64, f64)| {
            let at = Point {
                east: grid.centre.east + east,
                north: grid.centre.north + north,
            };
            let state = flight(grid, &[(seconds, height)])[0];
            State {
                at,
                cell: grid.cell_at(at),
                ..state
            }
        };
        points.iter().map(state).collect()
    }

    #[test]
    fn a_flight_counts_at_all_the_points_within_reach() {
        let grid = grid();
        let lattice = Lattice::over(&grid);
        let within = |places: &[Point]| -> BTreeSet<usize> {
            let point = |i: usize| Point {
                east: grid.origin.east + (i % lattice.columns) as f64 * STEP_M,
                north: grid.origin.north + (i / lattice.columns) as f64 * STEP_M,
            };
            (0..lattice.columns * lattice.rows)
                .filter(|&i| places.iter().any(|at| at.distance(point(i)) <= REACH_M))
                .collect()
        };
        let found = |points: &[(i64, f64, f64, f64)]| {
            evidence(&placed(&grid, points), None, None, LONG, &grid, &lattice)
        };
        for (east, north) in [
            (1_300.0, -7_100.0),
            (-49_000.0, 3_000.0),
            (2_000.0, 49_500.0),
            (45_000.0, -20_000.0),
        ] {
            let [low, lost, high, hole] = found(&[(0, east, north, 200.0)]);
            let place = placed(&grid, &[(0, east, north, 200.0)])[0].at;
            assert_eq!(low, within(&[place]), "{east} {north}");
            assert!(low.len() > 5 && lost.is_empty() && high.is_empty() && hole.is_empty());
        }
        // Out of the map, nothing.
        assert_eq!(
            found(&[(0, 60_000.0, 0.0, 200.0)]),
            <[BTreeSet<usize>; 4]>::default()
        );
        // In altitude, at the two ends and at three places between them.
        for (seconds, kind) in [(100, HIGH), (200, HIGH_LOST)] {
            for (east, north) in [(-3_000.0, 4_000.0), (30_000.0, 1_000.0)] {
                let to = (east + 15_000.0, north - 9_000.0);
                let ends = [(0, east, north, 9_000.0), (seconds, to.0, to.1, 9_000.0)];
                let way = |k: i32| {
                    let share = f64::from(k) / 4.0;
                    placed(
                        &grid,
                        &[(0, east + share * 15_000.0, north - share * 9_000.0, 0.0)],
                    )[0]
                };
                let places: Vec<Point> = (0..=4).map(way).map(|state| state.at).collect();
                let mut expected = <[BTreeSet<usize>; 4]>::default();
                expected[kind] = within(&places);
                assert_eq!(found(&ends), expected, "{seconds} {east}");
            }
        }
    }

    #[test]
    fn each_limit_is_where_it_is_said() {
        let grid = grid();
        let found = |points: &[(i64, f64, f64)]| {
            let points: Vec<_> = points
                .iter()
                .map(|&(s, east, height)| (s, east, 0.0, height))
                .collect();
            kinds(&placed(&grid, &points), None, LONG)
        };
        let [none, low, lost, high, hole] =
            [None, Some(LOW), Some(LOW_LOST), Some(HIGH), Some(HIGH_LOST)]
                .map(|kind| std::array::from_fn(|i| Some(i) == kind));
        // Near the ground.
        assert_eq!(found(&[(0, 0.0, 300.0)]), low);
        assert_eq!(found(&[(0, 0.0, 301.0)]), none);
        // In altitude: the height, the silence, the speed.
        assert_eq!(found(&[(0, 0.0, 3_000.0), (120, 6_000.0, 3_000.0)]), high);
        assert_eq!(found(&[(0, 0.0, 2_999.0), (120, 6_000.0, 3_000.0)]), none);
        assert_eq!(found(&[(0, 0.0, 3_000.0), (120, 6_000.0, 2_999.0)]), none);
        assert_eq!(found(&[(0, 0.0, 9e3), (121, 6_051.0, 9e3)]), hole);
        assert_eq!(found(&[(0, 0.0, 9e3), (121, 6_049.0, 9e3)]), none);
        assert_eq!(found(&[(0, -30_000.0, 9e3), (1_200, 30_001.0, 9e3)]), hole);
        assert_eq!(found(&[(0, -30_000.0, 9e3), (1_201, 30_100.0, 9e3)]), none);
        // The end of a descent and the beginning of a climb: the heights, and when.
        for sign in [1, -1] {
            let ends = |height: f64, higher: f64, seconds: i64| {
                let mut points = [
                    (0, 0.0, height),
                    (sign * seconds, 30_000.0, height + higher),
                ];
                points.sort_by_key(|point| point.0);
                found(&points)
            };
            assert_eq!(ends(301.0, 150.0, 300), lost);
            assert_eq!(ends(301.0, 149.0, 300), none);
            assert_eq!(ends(301.0, 150.0, 301), none);
            assert_eq!(ends(300.0, 150.0, 300), low);
            assert_eq!(ends(2_849.0, 150.0, 300), lost);
            assert_eq!(ends(3_000.0, -150.0, 300), none);
            assert_eq!(ends(3_000.0, 150.0, 300), hole);
        }
        // The flight of the aircraft before it, and the bounds of the period.
        let lattice = Lattice::over(&grid);
        let climb = placed(&grid, &[(0, 0.0, 0.0, 700.0), (100, 9_000.0, 0.0, 1_700.0)]);
        let lost_after = |before: Option<&State>, start: i64| {
            !evidence(&climb, before, None, (start, 2 * START), &grid, &lattice)[LOW_LOST]
                .is_empty()
        };
        for (seconds, expected) in [(300, false), (301, true)] {
            let before = placed(&grid, &[(-seconds, 0.0, 0.0, 700.0)]);
            assert_eq!(lost_after(Some(&before[0]), 0), expected);
            assert_eq!(lost_after(None, START - seconds * 1000), expected);
        }
        let descent = placed(
            &grid,
            &[(-100, 9_000.0, 0.0, 1_700.0), (0, 0.0, 0.0, 700.0)],
        );
        for (seconds, expected) in [(300, none), (301, lost)] {
            let after = placed(&grid, &[(seconds, 0.0, 0.0, 700.0)]);
            assert_eq!(kinds(&descent, Some(&after[0]), LONG), expected);
            assert_eq!(kinds(&descent, None, (0, START + seconds * 1000)), expected);
        }
    }

    #[test]
    fn the_flights_of_all_the_aircraft_make_the_map() {
        use crate::time::Hour;
        use crate::tracks::{clean, tests::point};
        let grid = grid();
        let terrain = Terrain::flat(&grid);
        let (_, lines, _) = clean(BTreeMap::new(), &grid, &terrain);
        // Points at some seconds, longitudes and heights, along the parallel of the centre.
        let flight = |address: u32, points: &[(i64, f64, f64)]| {
            let point = |&(seconds, lon, height): &(i64, f64, f64)| crate::trace::Point {
                geometric_altitude: Some((height / 0.3048) as f32).into(),
                ..point(START / 1000 + seconds, lon, 0.0)
            };
            Flight {
                address,
                points: points.iter().map(point).collect(),
            }
        };
        let low = |address| flight(address, &[(0, 9.0, 100.0), (10, 9.01, 100.0)]);
        let descent =
            |address, end: i64| flight(address, &[(end - 20, 8.98, 900.0), (end, 9.0, 700.0)]);
        let climb = |address, start: i64| {
            flight(address, &[(start, 9.0, 700.0), (start + 20, 9.02, 900.0)])
        };
        // The hour of these flights is 277, from -2800 to 800 seconds.
        let map = |flights: &[Flight], first: i64, last: i64| {
            let period = Period {
                first: Hour(first),
                last: Hour(last),
            };
            let found = of(flights, &grid, &terrain, &lines, period);
            assert_eq!(found.len(), grid.len());
            assert_eq!(found[0], Reception::Unknown);
            found[grid.cell_at(grid.centre).unwrap()]
        };
        let ends = |heard: u32, lost: u32| {
            let lost = (heard..heard + lost).map(|address| descent(address, 0));
            let flights: Vec<_> = (0..heard).map(low).chain(lost).collect();
            map(&flights, 270, 290)
        };
        assert_eq!(ends(4, 0), Reception::Unknown);
        assert_eq!(ends(7, 2), Reception::Good);
        assert_eq!(ends(6, 3), Reception::Fair);
        assert_eq!(ends(4, 4), Reception::Poor);
        let holes: Vec<_> = (0..5)
            .map(|address| flight(address, &[(-100, 8.87, 9e3), (100, 9.13, 9e3)]))
            .collect();
        assert_eq!(map(&holes, 270, 290), Reception::PoorAloft);
        // Received again a little later, under another callsign, none is lost, in whatever order they are given.
        for (seconds, expected) in [(100, Reception::Unknown), (400, Reception::Poor)] {
            let again = (0..5).flat_map(|address| [climb(address, seconds), descent(address, 0)]);
            assert_eq!(map(&again.collect::<Vec<_>>(), 270, 290), expected);
        }
        // Nor at the bounds of the period.
        let descents: Vec<_> = (0..5).map(|address| descent(address, 600)).collect();
        assert_eq!(map(&descents, 270, 277), Reception::Unknown);
        assert_eq!(map(&descents, 270, 278), Reception::Poor);
        let climbs: Vec<_> = (0..5).map(|address| climb(address, -2_600)).collect();
        assert_eq!(map(&climbs, 277, 290), Reception::Unknown);
        assert_eq!(map(&climbs, 276, 290), Reception::Poor);
    }
}
