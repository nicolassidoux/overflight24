//! Take-offs and landings, and the directions the runways are used in (`docs/METHOD.md`, section 5).

use std::collections::BTreeMap;

use crate::time::Hour;
use crate::tracks::{State, vertical_rate};

/// The end of a flight seen no higher, in metres, may be a movement whose ground was not received.
const HIGHEST_M: f64 = 300.0;
/// It climbs or descends at this rate, in m/s, or by this altitude, in metres, in some 30 s. Not by its height: the relief
/// under a level flight would count as a climb.
const RATE: f64 = 1.0;
const CLIMB_M: f64 = 50.0;
const CLIMB_MS: std::ops::RangeInclusive<i64> = 25_000..=35_000;
const CLIMB_AIM_MS: i64 = 30_000;
/// The ground is no further along the track, in metres.
const CONTACT_M: f64 = 3_000.0;

/// Where and when an aircraft leaves or meets the ground, carried along its track from a point in flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub distance: f64,
    /// From that point, in degrees from the true north.
    pub direction: f64,
    pub ms: i64,
    /// The height of that point, in metres.
    pub height: f64,
}

/// A take-off or a landing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Movement {
    /// The first point in flight after a take-off, or the last before a landing.
    pub at: usize,
    pub contact: Option<Contact>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    TakeOff,
    Landing,
}

/// The first take-off and the last landing of a flight on the map.
pub fn of(states: &[State]) -> (Option<Movement>, Option<Movement>) {
    let over = |i: usize| states[i].cell.is_some();
    let (last, mut pairs) = (states.len() - 1, 0..states.len() - 1);
    let up = pairs
        .clone()
        .find(|&i| states[i].on_ground && over(i) && !states[i + 1].on_ground);
    let down = pairs.rfind(|&i| !states[i].on_ground && states[i + 1].on_ground && over(i + 1));
    let end = |seen: Option<usize>, end: usize, kind| {
        let inferred = || (over(end) && is_movement(states, end, kind)).then_some(end);
        let at = seen.or_else(inferred)?;
        Some(Movement {
            at,
            contact: contact(states, at, kind),
        })
    };
    (
        end(up.map(|i| i + 1), 0, Kind::TakeOff),
        end(down, last, Kind::Landing),
    )
}

/// Whether the end of a flight, low, climbs after a take-off or descends to a landing.
fn is_movement(states: &[State], end: usize, kind: Kind) -> bool {
    let is_low = states[end]
        .height_on_map()
        .is_some_and(|height| height <= HIGHEST_M);
    let Some(low) = states[end].altitude.filter(|_| is_low) else {
        return false;
    };
    let away = if kind == Kind::TakeOff { 1.0 } else { -1.0 };
    if vertical_rate(states, end).is_some_and(|rate| rate * away > RATE) {
        return true;
    }
    let distance = |state: &State| (state.ms - states[end].ms).abs();
    let around = states
        .iter()
        .filter(|state| CLIMB_MS.contains(&distance(state)));
    let around =
        around.filter_map(|state| Some(((distance(state) - CLIMB_AIM_MS).abs(), state.altitude?)));
    around
        .min_by_key(|(from_aim, _)| *from_aim)
        .is_some_and(|(_, altitude)| altitude - low >= CLIMB_M)
}

fn contact(states: &[State], at: usize, kind: Kind) -> Option<Contact> {
    let state = &states[at];
    let height = state
        .height_on_map()
        .filter(|height| *height > 0.0 && *height <= HIGHEST_M)?;
    let (speed, track) = (state.ground_speed?, state.track?);
    let away = if kind == Kind::TakeOff { 1.0 } else { -1.0 };
    let rate = vertical_rate(states, at)
        .filter(|rate| rate * away >= RATE)?
        .abs();
    let distance = height * speed / rate;
    let late = (height / rate * 1000.0).round() as i64;
    let (direction, ms) = match kind {
        Kind::TakeOff => ((track + 180.0).rem_euclid(360.0), state.ms - late),
        Kind::Landing => (track, state.ms + late),
    };
    (distance <= CONTACT_M).then_some(Contact {
        distance,
        direction,
        ms,
        height,
    })
}

// Flows

/// The smoothing of the directions, a Gaussian of 4° over 12° either way, in millionths.
const WEIGHTS: [u64; 13] = [
    1_000_000, 969_233, 882_497, 754_840, 606_531, 457_833, 324_652, 216_265, 135_335, 79_560,
    43_937, 22_794, 11_109,
];
/// A flow has this share of the movements, in percent, within this many degrees of its direction.
const FLOW_SHARE: usize = 3;
const FLOW_DEGREES: f64 = 15.0;
/// A movement belongs to a flow within as many degrees.
const BELONGING_DEGREES: f64 = 5.0;
/// An hour is known with as many movements, and uses a flow with as many of its own and this share, in percent.
const HOUR_MOVEMENTS: usize = 3;
const HOUR_SHARE: usize = 10;

/// The directions, in degrees, in which aircraft take off and land; and those of each hour, for the hours known.
#[derive(Debug, PartialEq)]
pub struct Flows {
    pub directions: Vec<u16>,
    pub hours: BTreeMap<Hour, Vec<u16>>,
}

fn difference(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

impl Flows {
    /// Finds them from the hour and the track of each movement.
    pub fn of(movements: &[(Hour, f64)]) -> Self {
        let mut histogram = [0u64; 360];
        for (_, track) in movements {
            histogram[track.floor() as usize % 360] += 1;
        }
        let smooth = |d: usize| -> u64 {
            let side = (1..WEIGHTS.len())
                .map(|k| WEIGHTS[k] * (histogram[(d + k) % 360] + histogram[(d + 360 - k) % 360]));
            WEIGHTS[0] * histogram[d] + side.sum::<u64>()
        };
        let smoothed: Vec<u64> = (0..360).map(smooth).collect();
        let is_flow = |d: &usize| {
            let peak =
                smoothed[*d] > smoothed[(d + 359) % 360] && smoothed[*d] >= smoothed[(d + 1) % 360];
            let near = || {
                movements
                    .iter()
                    .filter(|(_, track)| difference(*track, *d as f64) <= FLOW_DEGREES)
                    .count()
            };
            peak && near() * 100 >= FLOW_SHARE * movements.len()
        };
        let directions: Vec<u16> = (0..360).filter(is_flow).map(|d| d as u16).collect();
        let belonging = |track: f64| {
            let near = directions
                .iter()
                .map(|d| (difference(track, f64::from(*d)), *d));
            near.filter(|(d, _)| *d <= BELONGING_DEGREES)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, d)| d)
        };
        let mut by_hour: BTreeMap<Hour, Vec<Option<u16>>> = BTreeMap::new();
        for (hour, track) in movements {
            by_hour.entry(*hour).or_default().push(belonging(*track));
        }
        let uses = |owners: &[Option<u16>], direction: u16| {
            let held = owners
                .iter()
                .filter(|owner| **owner == Some(direction))
                .count();
            held >= HOUR_MOVEMENTS && held * 100 >= HOUR_SHARE * owners.len()
        };
        let known = by_hour
            .into_iter()
            .filter(|(_, owners)| owners.len() >= HOUR_MOVEMENTS);
        let hours = known
            .map(|(h, o)| {
                (
                    h,
                    directions
                        .iter()
                        .copied()
                        .filter(|d| uses(&o, *d))
                        .collect(),
                )
            })
            .collect();
        Self { directions, hours }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Point;

    /// A flight at 70 m/s eastwards, a point every 5 s, with these heights in metres; 0 on the ground.
    fn flight(heights: &[f64]) -> Vec<State> {
        let state = |(i, height): (usize, &f64)| State {
            ms: i as i64 * 5000,
            at: Point {
                east: i as f64 * 350.0,
                north: 0.0,
            },
            cell: Some(0),
            on_ground: *height == 0.0,
            pressure_altitude: Some(*height),
            altitude: Some(*height),
            height: Some(*height),
            ground_speed: Some(70.0),
            track: Some(90.0),
        };
        heights.iter().enumerate().map(state).collect()
    }

    #[test]
    fn a_change_between_the_ground_and_the_air_is_a_movement() {
        let climb = flight(&[0.0, 0.0, 20.0, 45.0, 70.0, 95.0]);
        let (up, down) = of(&climb);
        let up = up.unwrap();
        assert_eq!((up.at, down), (2, None));
        // 20 m at 5 m/s: 4 s and 280 m back.
        let contact = up.contact.unwrap();
        assert_eq!((contact.ms, contact.direction), (6000, 270.0));
        assert!((contact.distance - 280.0).abs() < 1e-6);
        let descent: Vec<f64> = [95.0, 70.0, 45.0, 20.0, 0.0, 0.0].to_vec();
        let (up, down) = of(&flight(&descent));
        assert_eq!(
            (
                up,
                down.unwrap().at,
                down.unwrap().contact.unwrap().direction
            ),
            (None, 3, 90.0)
        );
    }

    #[test]
    fn a_movement_whose_ground_was_not_received_is_inferred() {
        let climb: Vec<f64> = (0..10).map(|i| 100.0 + 25.0 * f64::from(i)).collect();
        let (up, down) = of(&flight(&climb));
        assert!(up.is_some_and(|up| up.at == 0) && down.is_none());
        let high: Vec<f64> = climb.iter().map(|height| height + 250.0).collect();
        assert_eq!(of(&flight(&high)), (None, None));
        assert_eq!(of(&flight(&[200.0; 10])), (None, None));
    }

    #[test]
    fn the_relief_under_a_flight_is_not_a_climb() {
        let mut level = flight(&[200.0; 10]);
        for (state, height) in level.iter_mut().zip([100.0, 110.0, 120.0]) {
            state.height = Some(height);
        }
        assert_eq!(of(&level), (None, None));
    }

    #[test]
    fn the_flows_are_the_peaks_of_the_tracks() {
        let mut movements = Vec::new();
        for i in 0..60 {
            movements.push((
                Hour(i / 20),
                if i < 40 {
                    82.6 + (i % 3) as f64 * 0.4
                } else {
                    262.5
                },
            ));
        }
        movements.extend([(Hour(9), 10.0), (Hour(9), 83.0)]);
        let flows = Flows::of(&movements);
        assert_eq!(flows.directions, [83, 262]);
        assert_eq!(
            flows.hours,
            BTreeMap::from([
                (Hour(0), vec![83]),
                (Hour(1), vec![83]),
                (Hour(2), vec![262])
            ])
        );
        assert!(Flows::of(&[]).directions.is_empty());
    }

    #[test]
    fn a_landing_off_the_map_is_not_one_of_the_map() {
        let mut descent = flight(&[95.0, 70.0, 45.0, 20.0, 0.0, 0.0]);
        for state in &mut descent[4..] {
            state.cell = None;
        }
        assert_eq!(of(&descent), (None, None));
    }

    #[test]
    fn a_short_climb_is_told_by_its_rate_alone() {
        assert!(of(&flight(&[100.0, 110.0, 120.0])).0.is_some());
        // Not over 1 m/s.
        assert_eq!(of(&flight(&[100.0, 105.0, 110.0])), (None, None));
    }

    #[test]
    fn a_descent_is_told_by_the_height_30_s_before() {
        // Level at its end, whose rate tells nothing. The points 25, 30 and 35 s before it.
        let mut heights = [100.0; 14];
        for (i, height) in [(8, 140.0), (7, 160.0), (6, 100.0)] {
            heights[i] = height;
        }
        assert!(of(&flight(&heights)).1.is_some_and(|down| down.at == 13));
        heights[7] = 149.0;
        assert_eq!(of(&flight(&heights)).1, None);
    }

    #[test]
    fn a_contact_is_carried_from_a_low_point_only() {
        let descent = flight(&[95.0, 70.0, 45.0, 20.0, 0.0, 0.0]);
        // 20 m at 5 m/s: 4 s after the point at 15 s.
        let contact = of(&descent).1.unwrap().contact.unwrap();
        assert_eq!((contact.ms, contact.height), (19_000, 20.0));
        let up = of(&flight(&[0.0, 0.0, 400.0, 800.0, 1_200.0])).0.unwrap();
        assert_eq!((up.at, up.contact), (2, None));
        let mut climb = flight(&[0.0, 0.0, 20.0, 45.0, 70.0, 95.0]);
        climb[2].height = Some(0.0);
        assert_eq!(of(&climb).0.unwrap().contact, None);
    }

    #[test]
    fn a_flow_to_the_north_holds_the_tracks_of_both_sides() {
        let tracks = [357.5, 358.5, 359.5, 0.5, 0.5, 0.5, 1.5, 2.5, 3.5];
        let flows = Flows::of(&tracks.map(|track| (Hour(0), track)));
        assert_eq!(flows.directions, [0]);
        assert_eq!(flows.hours[&Hour(0)], [0]);
        // Two tracks near each other make one flow, between them.
        let near = Flows::of(&[(Hour(0), 80.5), (Hour(0), 84.5)]);
        assert_eq!(near.directions, [82]);
        // Three movements among 43 do not make an hour use a flow; among 23, they do.
        let hour = |hour, east, west| {
            [
                vec![(Hour(hour), 82.5); east],
                vec![(Hour(hour), 262.5); west],
            ]
            .concat()
        };
        let flows = Flows::of(&[hour(0, 40, 3), hour(1, 20, 3), hour(2, 0, 20)].concat());
        assert_eq!(flows.directions, [82, 262]);
        assert_eq!(
            flows.hours.into_values().collect::<Vec<_>>(),
            [vec![82], vec![82, 262], vec![262]]
        );
        assert!((difference(359.0, 2.0) - 3.0).abs() < 1e-9);
        assert_eq!(difference(10.0, 190.0), 180.0);
    }
}
