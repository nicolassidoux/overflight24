//! The path of a flight as straight segments, each with the sound of its two ends (`docs/METHOD.md`, section 8).

use crate::grid::Point;
use crate::movements::{Contact, Movement};
use crate::source::{Level, Part, Roll, Sound, is_too_high};
use crate::terrain::Terrain;
use crate::time::Hour;
use crate::tracks::State;

/// Two points further apart in time are not joined.
const LONGEST_MS: i64 = 60_000;
/// No source is nearer to the ground, in metres.
const LOWEST_M: f64 = 1.0;
/// The heights a climb or a descent is cut at (D29 § 3.6.4), in metres.
const HEIGHTS: [f64; 9] = [18.9, 41.5, 68.3, 102.1, 147.5, 214.9, 334.9, 609.6, 1_289.6];
/// Two heights nearer than this are one.
const SAME_M: f64 = 1e-3;
/// A segment along which the speed changes by more is cut into steps of this one, in m/s (D29 eq. 3-3, 3-5).
const SPEED_CHANGE: f64 = 10.29;
const SPEED_STEP: f64 = 10.0;

/// A run on the ground, with which a segment sounds otherwise behind or ahead of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Run {
    TakeOff,
    Landing,
}

/// Where a source is, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: Point,
    /// Over the ellipsoid, in metres.
    pub altitude: f64,
    /// Over its ground, known over the map only.
    pub height: Option<f64>,
    pub ms: i64,
}

/// The sound of an end, and its speed over the ground, in m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emission {
    pub level: Level,
    pub speed: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub places: [Place; 2],
    pub emissions: [Emission; 2],
    /// To the right, in radians.
    pub bank: f64,
    pub run: Option<Run>,
    /// The hour its sound is of; that of its beginning if none.
    hour: Option<Hour>,
}

/// A point of the flight that sounds.
type End = (Place, Emission);

impl Segment {
    pub fn between(from: End, to: End, run: Option<Run>, hour: Option<Hour>) -> Self {
        let bank = (from.1.level.bank + to.1.level.bank) / 2.0;
        Self {
            places: [from.0, to.0],
            emissions: [from.1, to.1],
            bank,
            run,
            hour,
        }
    }

    pub fn hour(&self) -> Hour {
        self.hour.unwrap_or(Hour::of(self.places[0].ms))
    }

    /// Whether it goes from a climb to a descent or back: its sound is then that of the quieter end.
    pub fn turns(&self) -> bool {
        self.emissions[0].level.phase != self.emissions[1].level.phase
    }

    fn has_length(&self) -> bool {
        let [a, b] = &self.places;
        a.at != b.at || a.altitude != b.altitude
    }

    /// Cuts it at points inside it, given in order.
    fn cut(self, cuts: impl Iterator<Item = Cut>) -> Vec<Self> {
        let [a, b] = self.places;
        let [first, second] = self.emissions;
        let inner = cuts.map(|cut| {
            let between = |a: f64, b: f64| a + cut.along * (b - a);
            let blend = |a: f64, b: f64| a + cut.share * (b - a);
            let place = Place {
                at: Point {
                    east: between(a.at.east, b.at.east),
                    north: between(a.at.north, b.at.north),
                },
                altitude: between(a.altitude, b.altitude),
                height: a.height.zip(b.height).map(|(a, b)| between(a, b)),
                ms: a.ms + ((b.ms - a.ms) as f64 * cut.elapsed).round() as i64,
            };
            let level = Level {
                thrust: cut.thrust,
                lamax: std::array::from_fn(|i| blend(first.level.lamax[i], second.level.lamax[i])),
                sel: std::array::from_fn(|i| blend(first.level.sel[i], second.level.sel[i])),
                ..first.level
            };
            let speed = cut.speed;
            (place, Emission { level, speed })
        });
        let mut pieces = Vec::new();
        let mut from = (a, first);
        for to in inner.chain([(b, second)]) {
            let emissions = if self.turns() {
                self.emissions
            } else {
                [from.1, to.1]
            };
            let places = [from.0, to.0];
            pieces.push(Self {
                places,
                emissions,
                ..self
            });
            from = to;
        }
        pieces
    }

    /// Cuts a climb or a descent finer near the ground.
    fn cut_by_height(self) -> Vec<Self> {
        let [Some(from), Some(to)] = self.places.map(|place| place.height) else {
            return vec![self];
        };
        let highest = from.max(to).min(HEIGHTS[8]);
        let far = |height: &f64| (height - highest).abs();
        let nearest = (0..9)
            .min_by(|a, b| far(&HEIGHTS[*a]).total_cmp(&far(&HEIGHTS[*b])))
            .unwrap();
        let inside = from.min(to) + SAME_M..from.max(to) - SAME_M;
        let mut heights: Vec<f64> = HEIGHTS[..=nearest]
            .iter()
            .map(|height| highest * height / HEIGHTS[nearest])
            .filter(|height| *height > inside.start && *height < inside.end)
            .collect();
        if to < from {
            heights.reverse();
        }
        let [first, second] = self.emissions;
        self.cut(heights.into_iter().map(|height| {
            let along = (height - from) / (to - from);
            let thrusts = [first.level.thrust, second.level.thrust];
            let (speed, thrust) = (
                root(first.speed, second.speed, along),
                root(thrusts[0], thrusts[1], along),
            );
            Cut {
                along,
                speed,
                thrust,
                share: share(thrusts, thrust).unwrap_or(0.0),
                elapsed: share([first.speed, second.speed], speed).unwrap_or(along),
            }
        }))
    }

    /// Cuts an acceleration into steps of the speed.
    fn cut_by_speed(self) -> Vec<Self> {
        let [first, second] = self.emissions;
        let change = second.speed - first.speed;
        let from_rest = self.run.is_some() && first.speed == 0.0;
        let is_whole =
            self.turns() || !self.has_length() || !(from_rest || change.abs() > SPEED_CHANGE);
        let count = if is_whole {
            1
        } else {
            (1.0 + change.abs() / SPEED_STEP) as usize
        };
        let n = count as f64;
        self.cut((1..count).map(|k| {
            let k = k as f64;
            let along =
                (2.0 * k * first.speed + k * k * change / n) / ((first.speed + second.speed) * n);
            let thrusts = [first.level.thrust, second.level.thrust];
            Cut {
                along,
                speed: first.speed + change * k / n,
                thrust: thrusts[0] + (thrusts[1] - thrusts[0]) * k / n,
                share: k / n,
                elapsed: k / n,
            }
        }))
    }
}

/// A point inside a segment: shares of its length, of the way from the sound of an end to that of the other, and of its
/// duration.
struct Cut {
    along: f64,
    share: f64,
    elapsed: f64,
    speed: f64,
    thrust: f64,
}

/// Between two values whose squares change evenly along a segment (D29 eq. 4-3, 4-4).
pub fn root(a: f64, b: f64, along: f64) -> f64 {
    (a * a + along * (b * b - a * a)).sqrt()
}

/// How far a value is from one to another, if they differ.
pub fn share([a, b]: [f64; 2], value: f64) -> Option<f64> {
    (a != b).then(|| (value - a) / (b - a))
}

/// The segments of a flight, in the order of time.
pub fn segments(
    states: &[State],
    sound: &Sound,
    take_off: Option<Movement>,
    landing: Option<Movement>,
    terrain: &Terrain,
) -> Vec<Segment> {
    let points = |roll: &Option<Roll>| roll.as_ref().map_or(0..0, |roll| roll.points.clone());
    let (up, down) = (points(&sound.take_off), points(&sound.landing));
    let end = |i: usize| -> Option<End> {
        let state = &states[i];
        let place = if state.on_ground {
            on_ground(state.at, terrain.ellipsoid[state.cell?], state.ms)
        } else {
            let raised = state
                .height_on_map()
                .map_or(0.0, |height| (LOWEST_M - height).max(0.0));
            Place {
                at: state.at,
                altitude: state.altitude? + raised,
                height: state.height_on_map().map(|height| height + raised),
                ms: state.ms,
            }
        };
        let (level, speed) = (sound.levels[i]?, state.ground_speed?);
        Some((place, Emission { level, speed }))
    };
    let leaving = contact(states, take_off, &sound.take_off, up.clone().next_back());
    let meeting = contact(states, landing, &sound.landing, down.clone().next());
    // The part missing at the outer end of a roll received in part.
    let missing = |roll: &Option<Roll>, i: usize, run: Run| -> Option<Segment> {
        let roll = roll.as_ref()?;
        let (outer, inner) = match run {
            Run::TakeOff => (roll.points.start, roll.points.start + 1),
            Run::Landing => (
                roll.points.end.checked_sub(1)?,
                roll.points.end.saturating_sub(2),
            ),
        };
        let part = roll
            .parts
            .first()
            .filter(|_| i == outer && !roll.points.is_empty())?;
        let state = &states[i];
        let on = match (state.track, run) {
            (Some(track), Run::TakeOff) => heading(track + 180.0),
            (Some(track), Run::Landing) => heading(track),
            (None, _) => {
                let (from, to) = (states[inner].at, state.at);
                let length = from.distance(to);
                let unit = |d: f64| if length > 0.0 { d / length } else { 0.0 };
                (unit(to.east - from.east), unit(to.north - from.north))
            }
        };
        Some(rebuilt(part, run, end(i)?.0, on, Hour::of(state.ms)))
    };

    let mut segments = Vec::new();
    let mut previous: Option<End> = None;
    for (i, state) in states.iter().enumerate() {
        let rolls = up.contains(&i) || down.contains(&i);
        if state.on_ground && !rolls || !state.on_ground && is_too_high(state) {
            continue;
        }
        let here = end(i);
        segments.extend(missing(&sound.take_off, i, Run::TakeOff));
        if let (Some(from), Some(to)) = (previous, here) {
            let run = match i {
                _ if up.contains(&(i - 1)) => Some(Run::TakeOff),
                _ if down.contains(&i) => Some(Run::Landing),
                _ => None,
            };
            let is_near = to.0.ms - from.0.ms <= LONGEST_MS;
            if is_near && (run.is_some() || from.1.speed > 0.0 && to.1.speed > 0.0) {
                segments.push(Segment::between(from, to, run, None));
            }
        }
        let ground = |contact: &Contact, (place, _): End| {
            let on = heading(contact.direction);
            let altitude = state.altitude.unwrap_or(place.altitude) - contact.height;
            (
                on_ground(place.at.moved(on, contact.distance), altitude, contact.ms),
                on,
            )
        };
        let hour = Hour::of(state.ms);
        if let (Some((_, contact, parts)), Some(to)) = (&leaving.filter(|(at, ..)| *at == i), here)
        {
            let (place, back) = ground(contact, to);
            segments.extend(
                parts
                    .iter()
                    .map(|part| rebuilt(part, Run::TakeOff, place, back, hour)),
            );
            segments.push(Segment::between((place, to.1), to, None, Some(hour)));
        }
        if let (Some((_, contact, parts)), Some(from)) =
            (&meeting.filter(|(at, ..)| *at == i), here)
        {
            let (mut place, on) = ground(contact, from);
            segments.push(Segment::between(from, (place, from.1), None, Some(hour)));
            for part in *parts {
                let segment = rebuilt(part, Run::Landing, place, on, hour);
                place = segment.places[1];
                segments.push(segment);
            }
        }
        segments.extend(missing(&sound.landing, i, Run::Landing));
        previous = here;
    }
    let by_height = segments.into_iter().flat_map(Segment::cut_by_height);
    by_height.flat_map(Segment::cut_by_speed).collect()
}

/// The contact of a movement with the ground, with the parts of a roll rebuilt whole, unless the points received lead to
/// it: `nearest` is the point of the roll next to the flight.
fn contact<'a>(
    states: &[State],
    movement: Option<Movement>,
    roll: &'a Option<Roll>,
    nearest: Option<usize>,
) -> Option<(usize, Contact, &'a [Part])> {
    let Movement { at, contact, .. } = movement?;
    if nearest.is_some_and(|i| (states[i].ms - states[at].ms).abs() <= LONGEST_MS) {
        return None;
    }
    let whole = roll.as_ref().filter(|roll| roll.points.is_empty());
    Some((at, contact?, whole.map_or(&[], |roll| &roll.parts)))
}

fn on_ground(at: Point, ground: f64, ms: i64) -> Place {
    Place {
        at,
        altitude: ground + LOWEST_M,
        height: Some(LOWEST_M),
        ms,
    }
}

/// A step of one metre along a track, east then north.
fn heading(track: f64) -> (f64, f64) {
    let track = track.to_radians();
    (libm::sin(track), libm::cos(track))
}

/// A part of a roll that was not received, from the place it is tied to: back from it for a take-off, on for a landing.
fn rebuilt(part: &Part, run: Run, tied: Place, on: (f64, f64), hour: Hour) -> Segment {
    let [first, second] = part.ends.map(|(speed, level)| Emission { level, speed });
    let duration = (2000.0 * part.length / (first.speed + second.speed)).round() as i64;
    let at = tied.at.moved(on, part.length);
    let other = |ms: i64| Place { at, ms, ..tied };
    match run {
        Run::TakeOff => {
            let start = other(tied.ms - duration);
            Segment::between((start, first), (tied, second), Some(run), Some(hour))
        }
        Run::Landing => {
            let stop = other(tied.ms + duration);
            Segment::between((tied, first), (stop, second), Some(run), Some(hour))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anp::Phase;

    /// An end, from its distance along a line to the north-east that begins elsewhere, its height and its speed.
    fn end(along: f64, height: f64, speed: f64, seconds: i64) -> End {
        let place = Place {
            at: Point {
                east: 1_000.0 + 0.6 * along,
                north: 2_000.0 + 0.8 * along,
            },
            altitude: 500.0 + height,
            height: Some(height),
            ms: 7_000 + seconds * 1000,
        };
        // The louder and the more thrust, the faster.
        let level = Level {
            phase: Phase::Departure,
            thrust: 100.0 * speed,
            bank: 0.0,
            lamax: [60.0 + speed; 10],
            sel: [70.0 + speed; 10],
        };
        (place, Emission { level, speed })
    }

    fn is_near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    /// Checks that the pieces follow each other from an end to the other, and gives where each one ends.
    fn ends(pieces: &[Segment], from: End, to: End) -> Vec<End> {
        let of = |segment: &Segment, i: usize| (segment.places[i], segment.emissions[i]);
        assert_eq!(of(&pieces[0], 0), from);
        assert_eq!(of(pieces.last().unwrap(), 1), to);
        assert!(
            pieces
                .windows(2)
                .all(|pair| of(&pair[0], 1) == of(&pair[1], 0))
        );
        pieces.iter().map(|piece| of(piece, 1)).collect()
    }

    #[test]
    fn a_segment_banks_as_its_two_ends_on_average() {
        let (mut from, mut to) = (end(0.0, 100.0, 80.0, 0), end(800.0, 100.0, 80.0, 10));
        (from.1.level.bank, to.1.level.bank) = (0.2, 0.4);
        let segment = Segment::between(from, to, None, None);
        assert!(is_near(segment.bank, 0.3));
        assert_eq!(segment.hour(), Hour::of(7_000));
        assert_eq!(
            Segment::between(from, to, None, Some(Hour(5))).hour(),
            Hour(5)
        );
    }

    #[test]
    fn an_acceleration_is_cut_into_even_steps_of_the_speed() {
        // From 20 to 65 m/s, evenly in time: 45 m/s make 5 steps of 9.
        let (from, to) = (end(0.0, 0.0, 20.0, 0), end(1_700.0, 0.0, 65.0, 40));
        let pieces = Segment::between(from, to, Some(Run::TakeOff), None).cut_by_speed();
        assert_eq!(pieces.len(), 5);
        for (k, (place, emission)) in (1..=5).map(f64::from).zip(ends(&pieces, from, to)) {
            let speed = 20.0 + 9.0 * k;
            assert!(
                is_near(emission.speed, speed) && is_near(emission.level.thrust, 100.0 * speed)
            );
            assert!(is_near(emission.level.lamax[3], 60.0 + speed));
            assert!(is_near(emission.level.sel[3], 70.0 + speed));
            assert_eq!(place.ms, 7_000 + 8_000 * k as i64);
            // As far as the mean speed since the beginning takes it.
            let along = (20.0 + speed) / 2.0 * 8.0 * k;
            assert!(
                is_near(place.at.east, 1_000.0 + 0.6 * along),
                "{k}: {place:?}"
            );
            assert!(
                is_near(place.at.north, 2_000.0 + 0.8 * along),
                "{k}: {place:?}"
            );
        }
        assert!(pieces.iter().all(|piece| piece.run == Some(Run::TakeOff)));
    }

    #[test]
    fn a_segment_is_cut_by_speed_only_where_it_must() {
        let count =
            |from: End, to: End, run| Segment::between(from, to, run, None).cut_by_speed().len();
        let still = end(0.0, 0.0, 50.0, 0);
        // 10.29 m/s are not too much; a little more is.
        assert_eq!(count(still, end(500.0, 0.0, 60.29, 9), None), 1);
        assert_eq!(count(still, end(500.0, 0.0, 60.5, 9), None), 2);
        assert_eq!(
            count(end(500.0, 0.0, 60.5, 9), end(1_000.0, 0.0, 50.0, 18), None),
            2
        );
        // A run from rest is, whatever it gains; not one already begun, nor what is not a run.
        assert_eq!(
            count(
                end(0.0, 0.0, 0.0, 0),
                end(5.0, 0.0, 10.0, 1),
                Some(Run::TakeOff)
            ),
            2
        );
        assert_eq!(
            count(
                end(0.0, 0.0, 1.0, 0),
                end(5.0, 0.0, 11.0, 1),
                Some(Run::TakeOff)
            ),
            1
        );
        assert_eq!(
            count(end(0.0, 0.0, 0.0, 0), end(5.0, 0.0, 10.0, 1), None),
            1
        );
        // One without a length cannot be; one that only climbs can.
        assert_eq!(count(still, end(0.0, 0.0, 90.0, 9), None), 1);
        assert_eq!(count(still, end(0.0, 90.0, 90.0, 9), None), 5);
        // Nor from a climb to a descent.
        let mut descending = end(500.0, 0.0, 90.0, 9);
        descending.1.level.phase = Phase::Approach;
        assert_eq!(count(still, descending, None), 1);
    }

    #[test]
    fn a_climb_is_cut_finer_near_the_ground() {
        // The heights of the method, stretched so that the nearest to the top is the top.
        let [low, high] = [end(0.0, 50.0, 80.0, 0), end(9_500.0, 1_000.0, 80.0, 119)];
        let expected =
            [68.3, 102.1, 147.5, 214.9, 334.9, 609.6].map(|height| height * 1_000.0 / 1_289.6);
        let climb = Segment::between(low, high, None, None).cut_by_height();
        let places: Vec<Place> = ends(&climb, low, high)
            .iter()
            .map(|(place, _)| *place)
            .collect();
        assert_eq!(places.len(), 7);
        for (place, height) in places.iter().zip(expected) {
            let along = 10.0 * (height - 50.0);
            assert!(is_near(place.height.unwrap(), height), "{place:?}");
            assert!(is_near(place.altitude, 500.0 + height), "{place:?}");
            assert!(is_near(place.at.east, 1_000.0 + 0.6 * along), "{place:?}");
        }
        // A descent is cut at the same places, in the other order.
        let descent = Segment::between(high, low, None, None).cut_by_height();
        let back: Vec<f64> = ends(&descent, high, low)
            .iter()
            .map(|(place, _)| place.altitude)
            .collect();
        assert!(
            back.iter()
                .zip(places[..6].iter().rev())
                .all(|(a, b)| is_near(*a, b.altitude))
        );
        assert_eq!(back.len(), 7);
        // One that begins at such a height is not cut there.
        let from_there = end(0.0, expected[1], 80.0, 0);
        assert_eq!(
            Segment::between(from_there, high, None, None)
                .cut_by_height()
                .len(),
            5
        );
        // Over the highest of these heights, and where the height is not known, nothing is cut.
        let [over, further] = [end(0.0, 1_300.0, 80.0, 0), end(5_000.0, 3_000.0, 80.0, 60)];
        assert_eq!(
            Segment::between(over, further, None, None)
                .cut_by_height()
                .len(),
            1
        );
        let mut unknown = high;
        unknown.0.height = None;
        assert_eq!(
            Segment::between(low, unknown, None, None)
                .cut_by_height()
                .len(),
            1
        );
    }

    #[test]
    fn a_climb_that_accelerates_does_it_evenly_in_time() {
        // The squares of the speed and of the thrust change evenly along the way (D29 eq. 4-3, 4-4).
        let (from, to) = (end(0.0, 0.0, 60.0, 0), end(5_000.0, 609.6, 80.0, 70));
        let pieces = Segment::between(from, to, None, None).cut_by_height();
        assert_eq!(pieces.len(), 8);
        for (place, emission) in ends(&pieces, from, to) {
            let along = place.height.unwrap() / 609.6;
            let speed = (3_600.0 + along * 2_800.0f64).sqrt();
            assert!(
                is_near(emission.speed, speed) && is_near(emission.level.thrust, 100.0 * speed)
            );
            assert!(
                is_near(emission.level.lamax[0], 60.0 + speed),
                "{emission:?}"
            );
            let ms = 7_000.0 + (speed - 60.0) / 20.0 * 70_000.0;
            assert!((place.ms as f64 - ms).abs() <= 0.51, "{place:?}");
        }
    }

    /// A level that tells which it is by its thrust.
    fn level(thrust: f64) -> Level {
        Level {
            phase: Phase::Departure,
            thrust,
            bank: 0.0,
            lamax: [60.0; 10],
            sel: [70.0; 10],
        }
    }

    /// A point some seconds after 1 h, as many times 80 m to the east as seconds, 400 m over the sea; not over the map.
    fn flying(seconds: i64) -> State {
        State {
            ms: 3_600_000 + seconds * 1000,
            at: Point {
                east: 80.0 * seconds as f64,
                north: 0.0,
            },
            cell: None,
            on_ground: false,
            pressure_altitude: None,
            altitude: Some(400.0),
            height: Some(300.0),
            ground_speed: Some(80.0),
            track: Some(90.0),
        }
    }

    /// The same on the ground, which is at 100 m.
    fn rolling(seconds: i64) -> State {
        State {
            cell: Some(0),
            on_ground: true,
            altitude: None,
            height: None,
            ..flying(seconds)
        }
    }

    fn terrain() -> Terrain {
        let centre = crate::place::LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = crate::grid::Grid::new(centre, 5, 1000);
        let mut terrain = Terrain::flat(&grid);
        terrain.ellipsoid.fill(100.0);
        terrain
    }

    fn sound(states: &[State], take_off: Option<Roll>, landing: Option<Roll>) -> Sound {
        let levels = (0..states.len()).map(|i| Some(level(i as f64))).collect();
        Sound {
            levels,
            take_off,
            landing,
        }
    }

    /// The ends of a segment: seconds after 1 h, metres to the east and altitude; then the thrusts and the run.
    fn told(segment: &Segment) -> ([[f64; 3]; 2], [f64; 2], Option<Run>) {
        assert!(
            segment
                .places
                .iter()
                .all(|place| place.at.north.abs() < 1e-6)
        );
        let place = |place: Place| {
            let round = |x: f64| (x * 1e6).round() / 1e6;
            [
                (place.ms - 3_600_000) as f64 / 1000.0,
                round(place.at.east),
                round(place.altitude),
            ]
        };
        (
            segment.places.map(place),
            segment.emissions.map(|end| end.level.thrust),
            segment.run,
        )
    }

    /// A part of 400 m, run through in 5 s at 80 m/s on average.
    fn part(thrusts: [f64; 2]) -> Part {
        Part {
            length: 400.0,
            ends: [(78.0, level(thrusts[0])), (82.0, level(thrusts[1]))],
        }
    }

    #[test]
    fn a_flight_not_received_on_the_ground_is_led_to_it() {
        let states = [0, 10, 20].map(flying);
        let contact = |at: usize, direction: f64, seconds: i64| {
            let contact = Contact {
                distance: 800.0,
                direction,
                ms: 3_600_000 + seconds * 1000,
                height: 250.0,
            };
            Some(Movement {
                at,
                contact: Some(contact),
            })
        };
        let roll = |parts| {
            Some(Roll {
                points: 0..0,
                parts,
            })
        };
        let sound = sound(
            &states,
            roll(vec![part([10.0, 11.0])]),
            roll(vec![part([20.0, 21.0]), part([22.0, 23.0])]),
        );
        let (up, down) = (contact(0, 270.0, -10), contact(2, 90.0, 30));
        let found = segments(&states, &sound, up, down, &terrain());
        // The ground is 250 m below the point in flight, and the source a metre over it.
        let expected = [
            (
                [[-15.0, -1_200.0, 151.0], [-10.0, -800.0, 151.0]],
                [10.0, 11.0],
                Some(Run::TakeOff),
            ),
            (
                [[-10.0, -800.0, 151.0], [0.0, 0.0, 400.0]],
                [0.0, 0.0],
                None,
            ),
            ([[0.0, 0.0, 400.0], [10.0, 800.0, 400.0]], [0.0, 1.0], None),
            (
                [[10.0, 800.0, 400.0], [20.0, 1_600.0, 400.0]],
                [1.0, 2.0],
                None,
            ),
            (
                [[20.0, 1_600.0, 400.0], [30.0, 2_400.0, 151.0]],
                [2.0, 2.0],
                None,
            ),
            (
                [[30.0, 2_400.0, 151.0], [35.0, 2_800.0, 151.0]],
                [20.0, 21.0],
                Some(Run::Landing),
            ),
            (
                [[35.0, 2_800.0, 151.0], [40.0, 3_200.0, 151.0]],
                [22.0, 23.0],
                Some(Run::Landing),
            ),
        ];
        assert_eq!(found.iter().map(told).collect::<Vec<_>>(), expected);
        // All that is rebuilt before the hour is of the hour of the flight.
        assert!(found.iter().all(|segment| segment.hour() == Hour(1)));
    }

    #[test]
    fn a_roll_received_in_part_is_completed_at_its_outer_end() {
        let states = [
            rolling(0),
            rolling(10),
            flying(20),
            flying(30),
            rolling(40),
            rolling(50),
        ];
        let roll = |points, thrusts| {
            Some(Roll {
                points,
                parts: vec![part(thrusts)],
            })
        };
        let whole = sound(&states, roll(0..2, [10.0, 11.0]), roll(4..6, [20.0, 21.0]));
        // Points received lead to these contacts: they do not serve.
        let contact = Contact {
            distance: 9e3,
            direction: 0.0,
            ms: 0,
            height: 1.0,
        };
        let movement = |at| {
            Some(Movement {
                at,
                contact: Some(contact),
            })
        };
        let expected = [
            (
                [[-5.0, -400.0, 101.0], [0.0, 0.0, 101.0]],
                [10.0, 11.0],
                Some(Run::TakeOff),
            ),
            (
                [[0.0, 0.0, 101.0], [10.0, 800.0, 101.0]],
                [0.0, 1.0],
                Some(Run::TakeOff),
            ),
            (
                [[10.0, 800.0, 101.0], [20.0, 1_600.0, 400.0]],
                [1.0, 2.0],
                Some(Run::TakeOff),
            ),
            (
                [[20.0, 1_600.0, 400.0], [30.0, 2_400.0, 400.0]],
                [2.0, 3.0],
                None,
            ),
            (
                [[30.0, 2_400.0, 400.0], [40.0, 3_200.0, 101.0]],
                [3.0, 4.0],
                Some(Run::Landing),
            ),
            (
                [[40.0, 3_200.0, 101.0], [50.0, 4_000.0, 101.0]],
                [4.0, 5.0],
                Some(Run::Landing),
            ),
            (
                [[50.0, 4_000.0, 101.0], [55.0, 4_400.0, 101.0]],
                [20.0, 21.0],
                Some(Run::Landing),
            ),
        ];
        let found = segments(&states, &whole, movement(2), movement(3), &terrain());
        assert_eq!(found.iter().map(told).collect::<Vec<_>>(), expected);
        // Without their tracks, the direction is that of the points, here on another parallel.
        let turned = states.map(|state| State {
            track: None,
            at: Point {
                north: 500.0,
                ..state.at
            },
            ..state
        });
        let mut found = segments(&turned, &whole, movement(2), movement(3), &terrain());
        for place in found.iter_mut().flat_map(|segment| &mut segment.places) {
            place.at.north -= 500.0;
        }
        assert_eq!(found.iter().map(told).collect::<Vec<_>>(), expected);
        // Two points at the same place tell none: the part is there too.
        let mut there = [rolling(0), flying(10)].map(|state| State {
            track: None,
            ..state
        });
        there[1].at = there[0].at;
        let sound = sound(&there, roll(0..1, [10.0, 11.0]), None);
        let found = segments(&there, &sound, None, None, &terrain());
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|segment| segment.places[0].at == segment.places[1].at)
        );
    }

    #[test]
    fn only_points_near_in_time_that_sound_are_joined() {
        let times = |states: &[State]| -> Vec<[i64; 2]> {
            let found = segments(states, &sound(states, None, None), None, None, &terrain());
            found
                .iter()
                .map(|segment| segment.places.map(|place| place.ms / 1000 - 3600))
                .collect()
        };
        assert_eq!(times(&[0, 60, 121, 130].map(flying)), [[0, 60], [121, 130]]);
        // What is on the ground without a roll and what is too high does not sound.
        let high = State {
            height: Some(1e5),
            ..flying(10)
        };
        assert_eq!(
            times(&[flying(0), high, flying(20), rolling(30)]),
            [[0, 20]]
        );
        // Nor what does not move or whose altitude is not known: nothing goes over it.
        let still = State {
            ground_speed: Some(0.0),
            ..flying(10)
        };
        assert_eq!(
            times(&[flying(0), still, flying(20), flying(30)]),
            [[20, 30]]
        );
        let unknown = State {
            altitude: None,
            ..flying(10)
        };
        assert_eq!(
            times(&[flying(0), unknown, flying(20), flying(30)]),
            [[20, 30]]
        );
        // None is lower than a metre over its ground.
        let low = |seconds, height| State {
            cell: Some(0),
            altitude: Some(100.0 + height),
            height: Some(height),
            ..flying(seconds)
        };
        let states = [low(0, 0.25), low(10, 1.5)];
        let found = segments(&states, &sound(&states, None, None), None, None, &terrain());
        let [first, second] = found[0].places;
        assert_eq!((first.altitude, first.height), (101.0, Some(1.0)));
        assert_eq!((second.altitude, second.height), (101.5, Some(1.5)));
    }

    #[test]
    fn a_contact_serves_unless_the_roll_received_is_near_it() {
        // The roll ends 60 s before the first point in flight, then a little more.
        for (seconds, count) in [(70, 2), (71, 2)] {
            let states = [rolling(0), rolling(10), flying(seconds)];
            let contact = Contact {
                distance: 800.0,
                direction: 270.0,
                ms: 3_600_000 + (seconds - 10) * 1000,
                height: 250.0,
            };
            let movement = Some(Movement {
                at: 2,
                contact: Some(contact),
            });
            let roll = Some(Roll {
                points: 0..2,
                parts: Vec::new(),
            });
            let found = segments(
                &states,
                &sound(&states, roll, None),
                movement,
                None,
                &terrain(),
            );
            assert_eq!(found.len(), count);
            let from_contact = told(&found[1]).0[0][0] == (seconds - 10) as f64;
            assert_eq!(from_contact, seconds == 71, "{seconds}");
        }
    }
}
