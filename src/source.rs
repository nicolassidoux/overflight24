//! The sound of an aircraft along its flight, found from the thrust its motion takes (`docs/METHOD.md`, section 7).

use std::collections::BTreeMap;
use std::ops::Range;

use libm::{atan, cos, hypot, sqrt};

use crate::air::{Air, GRAVITY, Weather, Wind};
use crate::anp::{Aircraft, Condition, Curve, Phase, Rating, Stage};
use crate::movements::Movement;
use crate::time::Hour;
use crate::tracks::{State, median, slope, turn, vertical_rate, window};
use crate::trips::Trip;

/// No level is needed higher over the ground, in metres.
const CEILING_M: f64 = 10_000.0;
/// An aircraft climbs or descends beyond this rate, in m/s.
const RATE: f64 = 1.0;
/// The least thrust, one pound, in N.
const LEAST_THRUST: f64 = 4.448;
/// A trip whose take-off is seen this late still gives the weight.
const LATE_MS: i64 = 60_000;
/// The bounds between the lengths of trip of the tables, in km.
const STAGES_KM: [f64; 10] = {
    const NM: f64 = 1.852;
    [
        500.0 * NM,
        1_000.0 * NM,
        1_500.0 * NM,
        2_500.0 * NM,
        3_500.0 * NM,
        4_500.0 * NM,
        5_500.0 * NM,
        6_500.0 * NM,
        7_500.0 * NM,
        8_500.0 * NM,
    ]
};
/// A take-off roll begins under this speed, in m/s.
const START_SPEED: f64 = 10.0;
/// The heights of the climb that show the thrust of the take-off, in metres.
const CLIMB_M: Range<f64> = 30.0..240.0;
/// The headwind the lengths of take-off of the tables are given for, in m/s.
const TABLE_HEADWIND: f64 = 4.115_556;

/// The sound at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub phase: Phase,
    /// Of an engine, corrected by the pressure, in N.
    pub thrust: f64,
    /// To the right, in radians.
    pub bank: f64,
    pub lamax: Curve,
    /// At the reference speed.
    pub sel: Curve,
}

/// A straight part of a roll that was not received, between its two ends with their speeds, in m/s.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub length: f64,
    pub ends: [(f64, Level); 2],
}

/// A run on the ground at a take-off or a landing: the points received, then what is rebuilt. Without any point, the
/// whole is rebuilt.
#[derive(Clone, Debug, PartialEq)]
pub struct Roll {
    pub points: Range<usize>,
    pub parts: Vec<Part>,
}

/// The sound of a flight: that of each of its points, and its rolls.
pub struct Sound {
    pub levels: Vec<Option<Level>>,
    pub take_off: Option<Roll>,
    pub landing: Option<Roll>,
}

/// What stands for an aircraft: one of the tables, the corrections of its levels and its trips.
pub struct Source<'a> {
    pub aircraft: &'a Aircraft,
    pub corrections: [f64; 2],
    pub trips: &'a [Trip],
    pub weather: &'a BTreeMap<Hour, Weather>,
}

/// The air over the runway.
struct Ground {
    air: Air,
    altitude: f64,
    wind: Wind,
    /// The way of the roll, if known.
    direction: Option<f64>,
}

impl Ground {
    fn of(from: &State, weather: &Weather, direction: Option<f64>) -> Option<Self> {
        let altitude = from.pressure_altitude? - from.height_on_map()?;
        let (air, wind) = (weather.at_pressure_altitude(altitude), weather.wind);
        Some(Self {
            air,
            altitude,
            wind,
            direction,
        })
    }

    fn condition(&self, airspeed: f64) -> Condition {
        Condition {
            air: self.air,
            altitude: self.altitude,
            airspeed,
        }
    }

    /// The speed over the ground at a calibrated airspeed.
    fn speed(&self, calibrated: f64) -> f64 {
        calibrated / sqrt(self.air.sigma()) - self.wind.against(self.direction)
    }
}

/// The phase of each point in flight: its own, or in level flight that before it, else after it, else a departure.
fn phases(rates: &[Option<f64>]) -> Vec<Option<Phase>> {
    let own = |rate: &Option<f64>| match (*rate)? {
        rate if rate > RATE => Some(Phase::Departure),
        rate if rate < -RATE => Some(Phase::Approach),
        _ => None,
    };
    let mut current = rates.iter().find_map(own).unwrap_or(Phase::Departure);
    let phase = |rate: &Option<f64>| {
        current = own(rate).unwrap_or(current);
        rate.map(|_| current)
    };
    rates.iter().map(phase).collect()
}

/// The points on the ground with a speed that follow each other, from the first given, and whether the roll is whole: up to
/// one whose speed ends it, or to a point in flight, which makes a touch-and-go.
fn walk<'a>(points: impl Iterator<Item = &'a State>, ends: impl Fn(f64) -> bool) -> (usize, bool) {
    let mut count = 0;
    for point in points {
        if !point.on_ground {
            return (count, true);
        }
        let Some(speed) = point.ground_speed else {
            break;
        };
        count += 1;
        if ends(speed) {
            return (count, true);
        }
    }
    (count, false)
}

/// Whether a point is above those that count.
pub fn is_too_high(state: &State) -> bool {
    state.height.is_some_and(|height| height > CEILING_M)
}

impl Source<'_> {
    pub fn sound(
        &self,
        states: &[State],
        take_off: Option<Movement>,
        landing: Option<Movement>,
    ) -> Sound {
        let rate = |at: usize| {
            let flies = !states[at].on_ground;
            flies.then(|| vertical_rate(states, at)).flatten()
        };
        let rates: Vec<Option<f64>> = (0..states.len()).map(rate).collect();
        let phases = phases(&rates);
        let in_flight = |at: usize| self.in_flight(states, at, rates[at]?, phases[at]?);
        let (mut levels, shares): (Vec<_>, Vec<_>) =
            (0..states.len()).map(|at| in_flight(at).unzip()).unzip();
        let up = take_off.and_then(|movement| self.take_off(states, &levels, &shares, movement));
        let down = landing.and_then(|movement| self.landing(states, &levels, movement));
        let (up, up_levels) = up.unzip();
        let (down, down_levels) = down.unzip();
        for (roll, found) in [(&down, down_levels), (&up, up_levels)] {
            if let (Some(roll), Some(found)) = (roll, found) {
                for (level, found) in levels[roll.points.clone()].iter_mut().zip(found) {
                    *level = Some(found);
                }
            }
        }
        Sound {
            levels,
            take_off: up,
            landing: down,
        }
    }

    /// The departure of the tables for the length of the trip under way.
    fn stage(&self, ms: i64) -> &Stage {
        let begun = self
            .trips
            .partition_point(|trip| trip.take_off_ms <= ms + LATE_MS);
        let trip = begun.checked_sub(1).map(|last| &self.trips[last]);
        let trip = trip.filter(|trip| trip.end.is_none_or(|end| end.ms >= ms));
        let length = trip.map_or(0.0, |trip| trip.end.map_or(trip.flown, |end| end.length));
        let number = 1 + STAGES_KM.partition_point(|bound| *bound <= length);
        self.aircraft.stage(number as u8)
    }

    fn level(&self, phase: Phase, thrust: f64, bank: f64) -> Level {
        let correction = self.corrections[phase as usize];
        let (lamax, sel) = self.aircraft.levels(phase, thrust);
        Level {
            phase,
            thrust,
            bank,
            lamax: lamax.map(|level| level + correction),
            sel: sel.map(|level| level + correction),
        }
    }

    /// The level at a point in flight, with the share its thrust is of the largest.
    fn in_flight(
        &self,
        states: &[State],
        at: usize,
        rate: f64,
        phase: Phase,
    ) -> Option<(Level, f64)> {
        let state = &states[at];
        if is_too_high(state) {
            return None;
        }
        let altitude = state.pressure_altitude?;
        let speed = state.ground_speed.filter(|speed| *speed > 0.0)?;
        let acceleration = slope(&window(states, at, |state| state.ground_speed)?);
        let stage = match phase {
            Phase::Departure => self.stage(state.ms),
            Phase::Approach => self.aircraft.stage(1),
        };
        let weather = self.weather.get(&Hour::of(state.ms))?;
        let air = weather.at_pressure_altitude(altitude);
        // The rate of the pressure altitude is that of a standard air.
        let climb = rate * air.kelvin / Air::standard(altitude).kelvin;
        let forward = weather.wind.airspeed(speed, state.track);
        let airspeed = hypot(forward, climb);
        let condition = Condition {
            air,
            altitude,
            airspeed,
        };
        let bank = turn(states, at).map_or(0.0, |turn| atan(speed * turn.to_radians() / GRAVITY));
        let flap = self.aircraft.flap(phase, stage, condition.calibrated());
        let of_weight = flap.drag * (forward / airspeed) / cos(bank)
            + climb / airspeed
            + acceleration / GRAVITY;
        let weight = self.aircraft.mass(phase, stage) * GRAVITY;
        let thrust = weight * of_weight / self.aircraft.engines / air.delta;
        let largest = self.aircraft.take_off_thrust?.thrust(&condition);
        let idle = self
            .aircraft
            .idle
            .map_or(0.0, |idle| idle.thrust(&condition));
        let thrust = thrust.max(idle).min(largest).max(LEAST_THRUST);
        Some((self.level(phase, thrust, bank), thrust / largest))
    }

    /// The roll that ends at the first point in flight, and the levels of its points.
    fn take_off(
        &self,
        states: &[State],
        levels: &[Option<Level>],
        shares: &[Option<f64>],
        movement: Movement,
    ) -> Option<(Roll, Vec<Level>)> {
        let from = &states[movement.at];
        let (count, start) = walk(states[..movement.at].iter().rev(), |speed| {
            speed < START_SPEED
        });
        let points = movement.at - count..movement.at;
        let stage = self.stage(from.ms);
        let rating = self.aircraft.take_off_thrust?;
        let weather = self.weather.get(&Hour::of(from.ms))?;
        let direction = movement
            .contact
            .map(|contact| (contact.direction + 180.0) % 360.0);
        let ground = Ground::of(from, weather, direction)?;
        let flap = self.aircraft.take_off_flap(stage)?;
        // The calibrated speed at the end of the roll (D29 eq. B-15).
        let lift_off = flap.c.map(|c| c * sqrt(stage.mass));
        let lift_off_airspeed = lift_off.map(|speed| speed / sqrt(ground.air.sigma()));

        let climb = states.iter().enumerate().skip(movement.at + 1);
        let climb = climb.filter_map(|(at, state)| Some((at, state.height_on_map()?)));
        let mut climb: Vec<f64> = climb
            .take_while(|(_, height)| *height <= CLIMB_M.end)
            .filter(|(at, height)| {
                let departs = levels[*at].is_some_and(|level| level.phase == Phase::Departure);
                *height >= CLIMB_M.start && departs
            })
            .filter_map(|(at, _)| shares[at])
            .collect();
        let share = if climb.is_empty() {
            1.0
        } else {
            median(&mut climb)
        };

        let level = |speed: f64| {
            let airspeed = match speed {
                0.0 => 0.0,
                _ => ground.wind.airspeed(speed, ground.direction),
            };
            // The thrust of a propeller is that of the end of the roll until then.
            let airspeed = match rating {
                Rating::Propeller(_) => airspeed.max(lift_off_airspeed?),
                Rating::Jet { .. } => airspeed,
            };
            let thrust = share * rating.thrust(&ground.condition(airspeed));
            Some(self.level(Phase::Departure, thrust.max(LEAST_THRUST), 0.0))
        };
        let seen = states[points.clone()].iter();
        let found = seen
            .map(|state| level(state.ground_speed?))
            .collect::<Option<_>>()?;
        let part = |length: f64, speed: f64| {
            let ends = [(0.0, level(0.0)?), (speed, level(speed)?)];
            Some(Part { length, ends })
        };
        let parts = if start {
            Vec::new()
        } else {
            let (b, calibrated) = (flap.b?, lift_off?);
            let largest = rating.thrust(&ground.condition(lift_off_airspeed?));
            let weight = stage.mass / ground.air.delta;
            // The whole roll: D29 eq. B-16 and B-17.
            let length = b * ground.air.theta() * weight * weight
                / (self.aircraft.engines * share * largest);
            let against = |wind: f64| (calibrated - wind) * (calibrated - wind);
            let headwind = ground.wind.against(ground.direction);
            let length = length * against(headwind) / against(TABLE_HEADWIND);
            let end = ground.speed(calibrated);
            // Up to the first point received. The acceleration seen does not serve: the first speed in flight is often still
            // that on the ground.
            let first = states[points.clone()].first();
            let speed = first.map_or(Some(end), |state| state.ground_speed)?;
            vec![part(
                length * (speed * speed / (end * end)).min(1.0),
                speed,
            )?]
        };
        Some((Roll { points, parts }, found))
    }

    /// The roll that begins at the last point in flight, and the levels of its points.
    fn landing(
        &self,
        states: &[State],
        levels: &[Option<Level>],
        movement: Movement,
    ) -> Option<(Roll, Vec<Level>)> {
        let from = &states[movement.at];
        let weather = self.weather.get(&Hour::of(from.ms))?;
        let steps = self.aircraft.landing_roll?;
        let direction = movement.contact.map(|contact| contact.direction);
        let ground = Ground::of(from, weather, direction)?;
        let [slowing, taxi] = [steps.speed, steps.taxi_speed].map(|speed| ground.speed(speed));
        let touchdown = from
            .ground_speed
            .filter(|speed| taxi > 0.0 && *speed > taxi)?;
        let after = movement.at + 1;
        let (count, end) = walk(states[after..].iter(), |speed| speed <= taxi);
        let points = after..after + count;

        let level = |thrust: f64| self.level(Phase::Approach, thrust.max(LEAST_THRUST), 0.0);
        // From the reverse thrust at the touchdown down to that of the taxi, as the speed falls.
        let [reverse, taxiing] =
            [steps.reverse, steps.taxi].map(|share| share * self.aircraft.static_thrust);
        let at_speed = |speed: f64| {
            let share = ((speed - taxi) / (touchdown - taxi)).clamp(0.0, 1.0);
            (speed, level(taxiing + (reverse - taxiing) * share))
        };
        let seen = states[points.clone()].iter();
        let found = seen
            .map(|state| Some(at_speed(state.ground_speed?).1))
            .collect::<Option<_>>()?;
        let part = |length: f64, ends| Part { length, ends };
        let parts = if points.is_empty() {
            let flown = level(levels[movement.at]?.thrust);
            let reversing = at_speed(touchdown);
            vec![
                part(steps.touchdown, [(touchdown, flown), reversing]),
                part(steps.distance, [reversing, at_speed(taxi)]),
            ]
        } else if end {
            Vec::new()
        } else {
            // What is left of the deceleration of the tables.
            let last = states[points.end - 1].ground_speed?;
            let left = (last * last - taxi * taxi) / (slowing * slowing - taxi * taxi);
            let length = steps.distance * left.min(1.0);
            vec![part(length, [at_speed(last), at_speed(taxi)])]
        };
        Some((Roll { points, parts }, found))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::anp;
    use crate::grid::Point;
    use crate::movements;
    use crate::trips::End;

    pub const STILL: Weather = Weather {
        celsius: 15.0,
        humidity: 70.0,
        pressure: 1013.25,
        wind: Wind {
            speed: 0.0,
            from: None,
        },
        elevation: 0.0,
    };

    /// A flight to the east, a point each 5 s from 1970-01-01T00: it leaves the ground at 80 m/s and climbs at 8 m/s.
    /// `seen_from` is the first point received, the seventh being the first in flight.
    pub fn departure(at: Point, seen_from: usize) -> Vec<State> {
        let mut east = at.east;
        (0..40)
            .map(|i| {
                let speed = (i as f64 * 80.0 / 6.0).min(80.0);
                let height = (i as f64 - 5.0).max(0.0) * 40.0;
                east += speed * 5.0;
                State {
                    ms: i * 5_000,
                    at: Point { east, ..at },
                    cell: Some(0),
                    on_ground: i < 6,
                    pressure_altitude: Some(height),
                    altitude: Some(height),
                    height: Some(height),
                    ground_speed: Some(speed),
                    track: Some(90.0),
                }
            })
            .skip(seen_from)
            .collect()
    }

    pub fn sound(states: &[State], trips: &[Trip]) -> Sound {
        let source = Source {
            aircraft: &anp::aircraft()["A320-211"],
            corrections: [0.0, 1.0],
            trips,
            weather: &BTreeMap::from([(Hour(0), STILL)]),
        };
        let (up, down) = movements::of(states);
        source.sound(states, up, down)
    }

    const ORIGIN: Point = Point {
        east: 0.0,
        north: 0.0,
    };

    #[test]
    fn the_thrust_balances_the_weight_and_the_drag() {
        let states = departure(ORIGIN, 0);
        let sound = sound(&states, &[]);
        let level = sound.levels[25].unwrap();
        assert_eq!((level.phase, level.bank), (Phase::Departure, 0.0));
        let a320 = &anp::aircraft()["A320-211"];
        let stage = a320.stage(1);
        let air = Air::standard(800.0);
        let airspeed = hypot(80.0, 8.0);
        let condition = Condition {
            air,
            altitude: 800.0,
            airspeed,
        };
        let drag = a320
            .flap(Phase::Departure, stage, condition.calibrated())
            .drag;
        let weight = stage.mass * GRAVITY;
        let expected = weight * (drag * 80.0 / airspeed + 8.0 / airspeed) / 2.0 / air.delta;
        assert!(
            (level.thrust / expected - 1.0).abs() < 1e-3,
            "{} {expected}",
            level.thrust
        );
        assert_eq!(level.sel, a320.levels(Phase::Departure, level.thrust).1);
    }

    #[test]
    fn a_long_trip_is_heavier_and_louder() {
        let states = departure(ORIGIN, 0);
        let trip = Trip {
            take_off_ms: 25_000,
            end: Some(End {
                ms: 9_000_000,
                length: 3_000.0,
            }),
            flown: 3_000.0,
        };
        let [short, long] =
            [&[][..], &[trip]].map(|trips| sound(&states, trips).levels[25].unwrap());
        assert!(long.thrust > short.thrust * 1.05 && long.lamax[3] > short.lamax[3]);
    }

    #[test]
    fn the_weight_is_that_of_the_length_of_the_trip_under_way() {
        // The aircraft of the tables with the most lengths of trip.
        let aircraft = anp::aircraft();
        let masses = |aircraft: &Aircraft| {
            let mut masses: Vec<f64> = (1..=11).map(|number| aircraft.stage(number).mass).collect();
            masses.dedup();
            masses
        };
        let aircraft = aircraft
            .values()
            .max_by_key(|aircraft| masses(aircraft).len())
            .unwrap();
        let known = masses(aircraft);
        assert!(known.len() >= 9, "{known:?}");
        let weather = BTreeMap::new();
        let mass = |trips: &[Trip], ms: i64| {
            let source = Source {
                aircraft,
                corrections: [0.0, 0.0],
                trips,
                weather: &weather,
            };
            source.stage(ms).mass
        };
        let trip = |take_off_ms: i64, end: Option<(i64, f64)>, flown: f64| Trip {
            take_off_ms,
            end: end.map(|(ms, length)| End { ms, length }),
            flown,
        };
        // The bounds of the tables, in nautical miles: D29, volume 2, the stage lengths.
        for (i, miles) in [500, 1_000, 1_500, 2_500, 3_500, 4_500, 5_500, 6_500]
            .into_iter()
            .enumerate()
        {
            let bound = f64::from(miles) * 1.852;
            for (length, number) in [(bound - 0.1, i), (bound + 0.1, i + 1)] {
                // Seen to its end, then not: the distance flown so far.
                assert_eq!(
                    mass(&[trip(0, Some((9_000, length)), 1.0)], 5_000),
                    known[number],
                    "{length}"
                );
                assert_eq!(
                    mass(&[trip(0, None, length)], 5_000),
                    known[number],
                    "{length}"
                );
            }
        }
        // The trip under way is the last begun, up to a minute after; before the first, and after its end, none is.
        let long = trip(100_000, Some((200_000, 4_000.0)), 0.0);
        let longer = trip(300_000, None, 9_000.0);
        let trips = [long, longer];
        for (ms, number) in [
            (39_999, 0),
            (40_000, 3),
            (200_000, 3),
            (200_001, 0),
            (239_999, 0),
            (240_000, 6),
        ] {
            assert_eq!(mass(&trips, ms), known[number], "{ms}");
        }
    }

    #[test]
    fn a_roll_is_received_or_rebuilt() {
        // Received from its beginning: nothing to rebuild.
        let whole = sound(&departure(ORIGIN, 0), &[]).take_off.unwrap();
        assert_eq!((whole.points, whole.parts), (0..6, vec![]));
        // Not received: the length of the tables, some 2 km for a weak climb.
        let states = departure(ORIGIN, 6);
        let rebuilt = sound(&states, &[]).take_off.unwrap();
        assert!(rebuilt.points.is_empty());
        assert!(
            (1_000.0..2_500.0).contains(&rebuilt.parts[0].length),
            "{rebuilt:?}"
        );
        // Received from 40 m/s: what comes before takes its share of that length, as the square of the speed.
        let mut states = departure(ORIGIN, 3);
        let part = sound(&states, &[]).take_off.unwrap();
        assert_eq!(part.points, 0..3);
        let [whole, begun] = [&rebuilt, &part].map(|roll| &roll.parts[0]);
        let share = begun.ends[1].0.powi(2) / whole.ends[1].0.powi(2);
        assert!((begun.length / whole.length - share).abs() < 1e-9);
        // Never over the whole.
        let mut fast = states.clone();
        for state in &mut fast[..3] {
            state.ground_speed = Some(150.0);
        }
        let fast = sound(&fast, &[]).take_off.unwrap();
        assert_eq!(fast.parts[0].length, whole.length);
        // The first point in flight repeats the last speed on the ground: little changes.
        states[3].ground_speed = states[2].ground_speed;
        let stale = sound(&states, &[]).take_off.unwrap();
        let ratio = stale.parts[0].length / begun.length;
        assert!((0.8..1.2).contains(&ratio), "{ratio}");
    }

    /// These points one after the other, 5 s apart.
    fn in_order(points: impl IntoIterator<Item = State>) -> Vec<State> {
        let timed = points.into_iter().zip(0..);
        timed
            .map(|(state, i)| State {
                ms: i * 5_000,
                ..state
            })
            .collect()
    }

    /// The departure played backwards, whose last points are not received.
    fn arrival(lacking: usize) -> Vec<State> {
        in_order(departure(ORIGIN, lacking).into_iter().rev())
    }

    #[test]
    fn a_landing_roll_received_in_part_ends_as_in_the_tables() {
        let rolls = |states: &[State]| sound(states, &[]).landing.unwrap();
        assert!(rolls(&arrival(6)).points.is_empty());
        let mut states = arrival(3);
        let roll = rolls(&states);
        let steps = anp::aircraft()["A320-211"].landing_roll.unwrap();
        let square = |speed: f64| speed * speed;
        let taxi = square(steps.taxi_speed);
        let share = (square(40.0) - taxi) / (square(steps.speed) - taxi);
        let left = roll.parts[0].length / steps.distance;
        assert!(
            share < 0.5 && (left / share - 1.0).abs() < 0.01,
            "{left} {share}"
        );
        // The last speed in flight has no part in it.
        states[33].ground_speed = Some(90.0);
        assert_eq!(rolls(&states).parts[0].length, roll.parts[0].length);
        // Never over the whole.
        for state in &mut states[34..] {
            state.ground_speed = Some(75.0);
        }
        assert_eq!(rolls(&states).parts[0].length, steps.distance);
    }

    #[test]
    fn nothing_is_rebuilt_of_a_touch_and_go() {
        let touch = || arrival(3).into_iter().chain(departure(ORIGIN, 3));
        let alone = sound(&in_order(touch()), &[]);
        // The last landing after a whole take-off, then the first take-off before a whole landing.
        let after = sound(
            &in_order(departure(ORIGIN, 0).into_iter().chain(touch())),
            &[],
        );
        let before = sound(&in_order(touch().chain(arrival(0))), &[]);
        for sound in [alone, after, before] {
            for roll in [sound.take_off.unwrap(), sound.landing.unwrap()] {
                assert!(!roll.points.is_empty() && roll.parts.is_empty(), "{roll:?}");
            }
        }
    }

    #[test]
    fn a_level_flight_keeps_the_phase_before_it() {
        let found = phases(&[None, Some(0.0), Some(3.0), Some(0.1), Some(-3.0), Some(0.0)]);
        use Phase::{Approach, Departure};
        let expected = [None, Some(Departure), Some(Departure), Some(Departure)];
        assert_eq!(found[..4], expected);
        assert_eq!(found[4..], [Some(Approach), Some(Approach)]);
        assert_eq!(phases(&[Some(0.0), Some(-3.0)]), [Some(Approach); 2]);
        // At the rate itself, it is still level.
        assert_eq!(phases(&[Some(-3.0), Some(1.0)]), [Some(Approach); 2]);
        assert_eq!(phases(&[Some(3.0), Some(-1.0)]), [Some(Departure); 2]);
    }

    /// A warm day under a low pressure, with a wind from the north-east.
    const WINDY: Weather = Weather {
        celsius: 28.0,
        humidity: 40.0,
        pressure: 985.0,
        wind: Wind {
            speed: 12.0,
            from: Some(40.0),
        },
        elevation: 0.0,
    };

    fn is_near(found: f64, expected: f64) -> bool {
        (found / expected - 1.0).abs() < 1e-6
    }

    /// In flight for 100 s from 1970-01-01T00, a point each 5 s: with a vertical speed, an acceleration and a turn to the
    /// right in degrees by second. After 50 s, at 100 m/s to the south-east, 1 000 m over the ground, which is at 500 m.
    fn turning(climb: f64, acceleration: f64, turn: f64) -> Vec<State> {
        let state = |i: i64| {
            let t = (i * 5 - 50) as f64;
            State {
                ms: i * 5_000,
                at: ORIGIN,
                cell: Some(0),
                on_ground: false,
                pressure_altitude: Some(1_500.0 + climb * t),
                altitude: Some(1_600.0 + climb * t),
                height: Some(1_000.0 + climb * t),
                ground_speed: Some(100.0 + acceleration * t),
                track: Some(130.0 + turn * t),
            }
        };
        (0..=20).map(state).collect()
    }

    #[test]
    fn the_thrust_follows_the_wind_the_air_the_turn_and_the_acceleration() {
        let aircraft = &anp::aircraft()["A320-211"];
        let weather = BTreeMap::from([(Hour(0), WINDY)]);
        // A trip under way of some 3 000 km, for the weight at the take-off.
        let trips = [Trip {
            take_off_ms: 0,
            end: None,
            flown: 3_000.0,
        }];
        let source = Source {
            aircraft,
            corrections: [0.5, 1.5],
            trips: &trips,
            weather: &weather,
        };
        let level = |climb: f64, acceleration: f64, turn: f64| {
            source
                .sound(&turning(climb, acceleration, turn), None, None)
                .levels[10]
                .unwrap()
        };
        let air = WINDY.at_pressure_altitude(1_500.0);
        let forward = WINDY.wind.airspeed(100.0, Some(130.0));
        // The forces of D29, at the centre of the turn.
        for (climb, acceleration, turn) in [(8.0, 0.5, 1.0), (5.0, 0.0, -2.0), (-3.0, 0.1, 1.5)] {
            let (phase, stage) = match climb > 0.0 {
                true => (Phase::Departure, aircraft.stage(4)),
                false => (Phase::Approach, aircraft.stage(1)),
            };
            let climb_there = climb * air.kelvin / Air::standard(1_500.0).kelvin;
            let airspeed = (forward * forward + climb_there * climb_there).sqrt();
            let condition = Condition {
                air,
                altitude: 1_500.0,
                airspeed,
            };
            let bank = (100.0 * f64::to_radians(turn) / GRAVITY).atan();
            let drag = aircraft.flap(phase, stage, condition.calibrated()).drag;
            let force = drag * forward / airspeed / bank.cos()
                + climb_there / airspeed
                + acceleration / GRAVITY;
            let expected = aircraft.mass(phase, stage) * GRAVITY * force / 2.0 / air.delta;
            let found = level(climb, acceleration, turn);
            assert_eq!(found.phase, phase);
            assert!(is_near(found.bank, bank), "{} {bank}", found.bank);
            assert!(
                is_near(found.thrust, expected),
                "{climb}: {} {expected}",
                found.thrust
            );
            let (lamax, sel) = aircraft.levels(phase, found.thrust);
            let correction = if climb > 0.0 { 0.5 } else { 1.5 };
            assert_eq!(found.lamax, lamax.map(|level| level + correction));
            assert_eq!(found.sel, sel.map(|level| level + correction));
        }
        // Never over the largest, nor under the idle.
        for (climb, rating) in [(60.0, aircraft.take_off_thrust), (-40.0, aircraft.idle)] {
            let climb_there = climb * air.kelvin / Air::standard(1_500.0).kelvin;
            let airspeed = forward.hypot(climb_there);
            let expected = rating.unwrap().thrust(&Condition {
                air,
                altitude: 1_500.0,
                airspeed,
            });
            let found = level(climb, 0.0, 0.0).thrust;
            assert!(
                is_near(found, expected.max(LEAST_THRUST)),
                "{climb}: {found} {expected}"
            );
        }
    }

    #[test]
    fn no_level_is_given_too_high_nor_without_what_it_takes() {
        let level = |change: &dyn Fn(&mut State)| {
            let mut states = turning(5.0, 0.0, 0.0);
            states.iter_mut().for_each(change);
            sound(&states, &[]).levels[10]
        };
        assert!(level(&|_| ()).is_some());
        assert!(level(&|state| state.height = Some(10_000.0)).is_some());
        assert!(level(&|state| state.height = Some(10_001.0)).is_none());
        assert!(level(&|state| state.ground_speed = Some(0.0)).is_none());
        assert!(level(&|state| state.on_ground = true).is_none());
        // No weather is known at two.
        assert!(level(&|state| state.ms += 7_200_000).is_none());
    }

    /// These points over a ground at 600 m.
    fn raised(mut states: Vec<State>) -> Vec<State> {
        for state in &mut states {
            state.pressure_altitude = state.pressure_altitude.map(|altitude| altitude + 600.0);
        }
        states
    }

    /// A movement whose contact is `direction` degrees away from the point.
    fn movement(at: usize, direction: f64) -> Movement {
        let contact = movements::Contact {
            distance: 500.0,
            direction,
            ms: 0,
            height: 0.0,
        };
        Movement {
            at,
            contact: Some(contact),
        }
    }

    #[test]
    fn a_take_off_takes_the_share_of_the_thrust_that_its_climb_shows() {
        let aircraft = &anp::aircraft()["A320-211"];
        let weather = BTreeMap::from([(Hour(0), WINDY)]);
        let source = Source {
            aircraft,
            corrections: [0.0, 0.0],
            trips: &[],
            weather: &weather,
        };
        let air = WINDY.at_pressure_altitude(600.0);
        let rating = aircraft.take_off_thrust.unwrap();
        let thrust = |airspeed: f64| {
            0.85 * rating.thrust(&Condition {
                air,
                altitude: 600.0,
                airspeed,
            })
        };
        let rolling = |speed: f64| {
            thrust(if speed == 0.0 {
                0.0
            } else {
                WINDY.wind.airspeed(speed, Some(90.0))
            })
        };
        for seen_from in [0, 3, 6] {
            let states = raised(departure(ORIGIN, seen_from));
            let at = 6 - seen_from;
            // The shares count from 80 to 240 m, those of a departure alone: 0.7, 0.8, 0.9 and 0.95.
            let mut shares = vec![Some(0.1); states.len()];
            let mut levels = vec![Some(source.level(Phase::Departure, 1e5, 0.0)); states.len()];
            for (i, share) in [0.7, 0.8, 0.95, 0.2, 0.9].into_iter().enumerate() {
                shares[at + 1 + i] = Some(share);
            }
            levels[at + 4] = Some(source.level(Phase::Approach, 1e5, 0.0));
            // The runway is behind, to the west: the roll goes to the east.
            let (roll, found) = source
                .take_off(&states, &levels, &shares, movement(at, 270.0))
                .unwrap();
            assert_eq!(roll.points, 0..at);
            for (state, level) in states.iter().zip(&found) {
                let expected = rolling(state.ground_speed.unwrap());
                assert!(
                    is_near(level.thrust, expected),
                    "{} {expected}",
                    level.thrust
                );
                assert_eq!((level.phase, level.bank), (Phase::Departure, 0.0));
            }
            assert_eq!(found.len(), at);
            if seen_from == 0 {
                assert!(roll.parts.is_empty());
                continue;
            }
            // D29 eq. B-15 to B-17.
            let stage = aircraft.stage(1);
            let flap = aircraft.take_off_flap(stage).unwrap();
            let calibrated = flap.c.unwrap() * stage.mass.sqrt();
            let headwind = WINDY.wind.against(Some(90.0));
            let end = calibrated / air.sigma().sqrt() - headwind;
            let largest = thrust(calibrated / air.sigma().sqrt());
            let whole = flap.b.unwrap() * air.theta() * (stage.mass / air.delta).powi(2)
                / (2.0 * largest)
                * ((calibrated - headwind) / (calibrated - TABLE_HEADWIND)).powi(2);
            let speed = if at == 0 {
                end
            } else {
                states[0].ground_speed.unwrap()
            };
            let [part] = &roll.parts[..] else {
                panic!("{roll:?}")
            };
            assert!(
                is_near(part.length, whole * (speed / end).powi(2)),
                "{} {whole}",
                part.length
            );
            assert_eq!(part.ends[0].0, 0.0);
            assert!(is_near(part.ends[1].0, speed));
            assert!(is_near(part.ends[0].1.thrust, rolling(0.0)));
            assert!(is_near(part.ends[1].1.thrust, rolling(speed)));
        }
    }

    #[test]
    fn no_landing_is_told_slower_than_the_taxi_nor_in_a_wind_faster_than_it() {
        let aircraft = &anp::aircraft()["A320-211"];
        let rolls = |speed: f64, wind: f64| {
            let wind = Wind {
                speed: wind,
                from: Some(90.0),
            };
            let weather = BTreeMap::from([(Hour(0), Weather { wind, ..STILL })]);
            let source = Source {
                aircraft,
                corrections: [0.0, 0.0],
                trips: &[],
                weather: &weather,
            };
            let mut states = arrival(0);
            states[33].ground_speed = Some(speed);
            let levels = vec![Some(source.level(Phase::Approach, 2e4, 0.0)); states.len()];
            source
                .landing(&states, &levels, movement(33, 90.0))
                .is_some()
        };
        assert!(rolls(80.0, 0.0));
        assert!(!rolls(5.0, 0.0));
        assert!(!rolls(80.0, 40.0));
    }

    #[test]
    fn a_landing_goes_from_the_reverse_thrust_to_that_of_the_taxi() {
        let aircraft = &anp::aircraft()["A320-211"];
        let weather = BTreeMap::from([(Hour(0), WINDY)]);
        let source = Source {
            aircraft,
            corrections: [0.0, 0.0],
            trips: &[],
            weather: &weather,
        };
        let steps = aircraft.landing_roll.unwrap();
        let air = WINDY.at_pressure_altitude(600.0);
        let over_ground =
            |calibrated: f64| calibrated / air.sigma().sqrt() - WINDY.wind.against(Some(90.0));
        let [slowing, taxi] = [steps.speed, steps.taxi_speed].map(over_ground);
        let thrust = |speed: f64| {
            let share = ((speed - taxi) / (80.0 - taxi)).clamp(0.0, 1.0);
            aircraft.static_thrust * (steps.taxi + share * (steps.reverse - steps.taxi))
        };
        for lacking in [0, 3, 6] {
            let states = raised(arrival(lacking));
            let at = 33;
            assert!(!states[at].on_ground && states[at].ground_speed == Some(80.0));
            let levels = vec![Some(source.level(Phase::Approach, 2e4, 0.0)); states.len()];
            let (roll, found) = source
                .landing(&states, &levels, movement(at, 90.0))
                .unwrap();
            for (state, level) in states[at + 1..].iter().zip(&found) {
                let expected = thrust(state.ground_speed.unwrap());
                assert!(
                    is_near(level.thrust, expected),
                    "{} {expected}",
                    level.thrust
                );
                assert_eq!((level.phase, level.bank), (Phase::Approach, 0.0));
            }
            assert_eq!(
                (roll.points.start, roll.points.len()),
                (at + 1, found.len())
            );
            let ends = |part: &Part| part.ends.map(|(speed, level)| (speed, level.thrust));
            match lacking {
                0 => assert!(roll.parts.is_empty() && found.len() > 3),
                3 => {
                    let [part] = &roll.parts[..] else {
                        panic!("{roll:?}")
                    };
                    let last = states.last().unwrap().ground_speed.unwrap();
                    let left = (last * last - taxi * taxi) / (slowing * slowing - taxi * taxi);
                    assert!(is_near(part.length, steps.distance * left));
                    assert!(
                        is_near(ends(part)[0].1, thrust(last))
                            && is_near(ends(part)[1].1, thrust(taxi))
                    );
                    assert!(ends(part)[0].0 == last && is_near(ends(part)[1].0, taxi));
                }
                _ => {
                    let [first, second] = &roll.parts[..] else {
                        panic!("{roll:?}")
                    };
                    assert_eq!(
                        (first.length, second.length),
                        (steps.touchdown, steps.distance)
                    );
                    assert_eq!(ends(first)[0], (80.0, 2e4));
                    assert!(
                        is_near(ends(first)[1].1, thrust(80.0))
                            && ends(first)[1] == ends(second)[0]
                    );
                    assert!(
                        is_near(ends(second)[1].0, taxi)
                            && is_near(ends(second)[1].1, thrust(taxi))
                    );
                }
            }
        }
    }
}
