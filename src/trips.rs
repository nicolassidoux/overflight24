//! The trips of each aircraft, wherever they go: their length gives the weight at take-off (`docs/METHOD.md`, section 5).

use std::collections::VecDeque;

use crate::place::LatLon;
use crate::trace::Point;

const KNOT: f64 = 1.852 / 3600.0;
/// A take-off after a silence is seen at or under this altitude, in feet; after the ground, at or under that of the highest
/// airports.
const TAKE_OFF_FT: f64 = 2_500.0;
const HIGHEST_TAKE_OFF_FT: f64 = 15_000.0;
/// It climbs above this one, or as much higher as it began above `TAKE_OFF_FT`, in this time.
const CLIMB_FT: f64 = 6_000.0;
const CLIMB_MS: i64 = 1_200_000;
/// It comes from the ground in this time, or from a silence longer than the next.
const FROM_GROUND_MS: i64 = 180_000;
const SILENCE_MS: i64 = 600_000;
/// A longer gap is a break.
const BREAK_MS: i64 = 300_000;
/// An aircraft at this altitude, in feet, is on its way.
const HIGH_FT: f64 = 10_000.0;
/// At the end of a descent, it is this far below the highest point, and lower than it was this long before.
const BELOW_TOP_FT: f64 = 5_000.0;
const DESCENT_MS: i64 = 240_000;
/// The speeds, in km/s, at which an aircraft may have flown across a break.
const BRIDGED: std::ops::RangeInclusive<f64> = 200.0 * KNOT..=650.0 * KNOT;
/// A faster move in less than this time is a wrong position.
const JUMP_MS: i64 = 1_800_000;
/// After a stop, it climbs by this much.
const STOP_CLIMB_FT: f64 = 3_000.0;
const GLIDE_DEGREES: f64 = 3.0;
const KM_PER_FOOT: f64 = 0.3048e-3;

/// A trip, from its take-off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trip {
    pub take_off_ms: i64,
    /// Its end, if it was seen.
    pub end: Option<End>,
    /// The greatest distance from the take-off seen, in km.
    pub flown: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    pub ms: i64,
    /// From the take-off, in km.
    pub length: f64,
}

#[derive(Clone, Copy)]
struct Seen {
    ms: i64,
    at: LatLon,
    altitude: Option<f64>,
    ground: bool,
    track: Option<f64>,
}

/// Something to be decided from points not received yet.
struct Wait;

/// The points of an aircraft that a decision may still need.
#[derive(Default)]
struct Window {
    seen: VecDeque<Seen>,
    /// How many points went before them.
    gone: usize,
    /// Whether the next point comes after a long silence.
    silent: bool,
    ended: bool,
}

impl Window {
    fn get(&self, index: usize) -> Result<Option<Seen>, Wait> {
        match self.seen.get(index - self.gone) {
            None if !self.ended => Err(Wait),
            seen => Ok(seen.copied()),
        }
    }

    /// The same, for a decision that a long silence settles as the end would.
    fn get_soon(&self, index: usize) -> Result<Option<Seen>, Wait> {
        match self.get(index) {
            Err(Wait) if self.silent => Ok(None),
            seen => seen,
        }
    }

    fn before(&self, index: usize) -> impl Iterator<Item = &Seen> {
        self.seen.range(..index - self.gone).rev()
    }

    /// Whether the aircraft takes off at `index`: low, from the ground or a silence, and soon high without landing.
    fn takes_off(&self, index: usize) -> Result<bool, Wait> {
        let Some(this) = self.get_soon(index)? else {
            return Ok(false);
        };
        let Some(low) = this.altitude.filter(|_| !this.ground) else {
            return Ok(false);
        };
        let from_ground = self
            .before(index)
            .take_while(|b| this.ms - b.ms <= FROM_GROUND_MS)
            .any(|b| b.ground);
        let from_silence = self
            .before(index)
            .next()
            .is_none_or(|b| this.ms - b.ms > SILENCE_MS);
        let is_low = low <= TAKE_OFF_FT || from_ground && low <= HIGHEST_TAKE_OFF_FT;
        if !is_low || !from_ground && !from_silence {
            return Ok(false);
        }
        let high = CLIMB_FT + (low - TAKE_OFF_FT).max(0.0);
        for next in index + 1.. {
            match self.get_soon(next)? {
                Some(after) if after.ground || after.ms - this.ms > CLIMB_MS => return Ok(false),
                Some(after) if after.altitude.is_some_and(|altitude| altitude > high) => {
                    return Ok(true);
                }
                Some(_) => {}
                None => return Ok(false),
            }
        }
        unreachable!()
    }

    /// Whether the aircraft climbs again at `index`, after a break.
    fn climbs_again(&self, index: usize) -> Result<bool, Wait> {
        let Some(start) = self.get_soon(index)? else {
            return Ok(false);
        };
        if let Some(low) = start.altitude {
            for next in index + 1.. {
                match self.get_soon(next)? {
                    Some(after) if after.ms - start.ms <= SILENCE_MS => {
                        if after
                            .altitude
                            .is_some_and(|altitude| altitude >= low + STOP_CLIMB_FT)
                        {
                            return Ok(true);
                        }
                    }
                    _ => break,
                }
            }
        }
        let mut previous = start.ms;
        for next in index.. {
            match self.get_soon(next)? {
                Some(this) if this.ms - previous <= BREAK_MS => previous = this.ms,
                _ => return Ok(false),
            }
            if self.takes_off(next)? {
                return Ok(true);
            }
        }
        unreachable!()
    }
}

/// A trip being followed.
struct Following {
    take_off: Seen,
    last: Seen,
    next: usize,
    /// The points of the last moments, which a descent looks back to, and the last point before them.
    recent: VecDeque<Seen>,
    earlier: Option<Seen>,
    top: f64,
    flown: f64,
}

impl Following {
    fn new(take_off: Seen, index: usize) -> Self {
        let recent = VecDeque::from([take_off]);
        let top = take_off.altitude.unwrap_or(f64::MIN);
        Self {
            take_off,
            last: take_off,
            next: index + 1,
            recent,
            earlier: None,
            top,
            flown: 0.0,
        }
    }

    fn end(&self, ms: i64, at: LatLon) -> End {
        let length = self.take_off.at.distance_km(at).max(self.flown);
        End { ms, length }
    }

    /// Goes on to the end of the trip, which may not be seen, and gives where to seek the next take-off.
    fn follow(&mut self, window: &Window) -> Result<(Option<End>, usize), Wait> {
        loop {
            let Some(after) = window.get(self.next)? else {
                return Ok((self.descended(), self.next));
            };
            let gap = after.ms - self.last.ms;
            let speed = self.last.at.distance_km(after.at) / (gap as f64 / 1000.0);
            if speed > *BRIDGED.end() && gap < JUMP_MS {
                self.next += 1;
                continue;
            }
            if after.ground && gap <= SILENCE_MS {
                return Ok((Some(self.end(after.ms, after.at)), self.next + 1));
            }
            if gap > BREAK_MS && !self.is_bridged(after, speed) {
                let low = after.ground || after.altitude.is_some_and(|altitude| altitude < HIGH_FT);
                let mut end = self.descended();
                if end.is_none()
                    && speed < *BRIDGED.start()
                    && low
                    && window.climbs_again(self.next)?
                {
                    end = Some(self.end(after.ms, after.at));
                }
                return Ok((end, self.next));
            }
            self.keep(after);
            self.next += 1;
        }
    }

    fn is_bridged(&self, after: Seen, speed: f64) -> bool {
        let (Some(before), Some(then)) = (self.last.altitude, after.altitude) else {
            return false;
        };
        !after.ground
            && before >= HIGH_FT
            && (then >= HIGH_FT || then < before)
            && BRIDGED.contains(&speed)
    }

    fn keep(&mut self, this: Seen) {
        self.last = this;
        self.recent.push_back(this);
        while let Some(oldest) = self
            .recent
            .pop_front_if(|seen| seen.ms <= this.ms - DESCENT_MS)
        {
            if oldest.altitude.is_some() {
                self.earlier = Some(oldest);
            }
        }
        self.top = this
            .altitude
            .map_or(self.top, |altitude| self.top.max(altitude));
        self.flown = self.flown.max(self.take_off.at.distance_km(this.at));
    }

    /// The end of the trip if the aircraft was coming down when last seen: its descent goes on along its track.
    fn descended(&self) -> Option<End> {
        let altitude = self.last.altitude?;
        let earlier = self.earlier?.altitude?;
        if altitude >= HIGH_FT || altitude > self.top - BELOW_TOP_FT || altitude >= earlier {
            return None;
        }
        let left = altitude.max(0.0) * KM_PER_FOOT / libm::tan(GLIDE_DEGREES.to_radians());
        let end = self
            .last
            .track
            .map_or(self.last.at, |track| self.last.at.ahead(track, left));
        Some(self.end(self.last.ms, end))
    }
}

/// Finds the trips of an aircraft as its points come, in the order of time.
#[derive(Default)]
pub struct Follower {
    window: Window,
    from: usize,
    previous: Option<i64>,
    following: Option<Following>,
    trips: Vec<Trip>,
}

impl Follower {
    pub fn add(&mut self, points: &[Point]) {
        self.window.silent &= points.is_empty();
        for point in points {
            if self
                .window
                .seen
                .back()
                .is_some_and(|last| last.ms >= point.ms)
            {
                continue;
            }
            self.window.seen.push_back(Seen {
                ms: point.ms,
                at: LatLon {
                    lat: point.lat,
                    lon: point.lon,
                },
                altitude: point.pressure_altitude.get(),
                ground: point.on_ground,
                track: point.track.get(),
            });
        }
        self.decide();
    }

    /// Nothing comes before `until`: after a long silence, all is decided that can be, and the last point is enough to go
    /// on. Tens of thousands of aircraft are seen once and never again.
    pub fn rest(&mut self, until: i64) {
        let Some(last) = self.window.seen.back().map(|seen| seen.ms) else {
            return;
        };
        if self.window.silent || until - last <= CLIMB_MS {
            return;
        }
        self.window.silent = true;
        self.decide();
        let window = &mut self.window;
        let next = self
            .following
            .as_ref()
            .map_or(self.from, |following| following.next);
        // All were looked at: `next` is that of the point to come.
        debug_assert_eq!(next, window.gone + window.seen.len());
        window.gone = next - 1;
        window.seen = VecDeque::from_iter(window.seen.pop_back());
        if let Some(following) = &mut self.following {
            following.recent.retain(|seen| seen.altitude.is_some());
            following.recent = VecDeque::from_iter(following.recent.pop_back());
        }
    }

    pub fn end(mut self) -> Vec<Trip> {
        self.window.ended = true;
        self.decide();
        self.trips
    }

    fn decide(&mut self) {
        while self.step().is_ok_and(|more| more) {}
        // The points no decision will need again.
        let next = self
            .following
            .as_ref()
            .map_or(self.from, |following| following.next);
        let window = &mut self.window;
        let reference = window
            .seen
            .get(next - window.gone)
            .or(window.seen.back())
            .map_or(0, |seen| seen.ms);
        while next > window.gone + 1 && window.seen[0].ms < reference - FROM_GROUND_MS {
            window.seen.pop_front();
            window.gone += 1;
        }
        // Tens of thousands of aircraft are followed at once: none keeps the room of a whole day. The points are copied, for
        // a block made smaller where it is would leave around it holes that nothing fills.
        window.seen = window.seen.iter().copied().collect();
        if let Some(following) = &mut self.following {
            following.recent = following.recent.iter().copied().collect();
        }
    }

    /// Takes one decision; false when there is nothing left.
    fn step(&mut self) -> Result<bool, Wait> {
        if let Some(following) = &mut self.following {
            let (end, from) = following.follow(&self.window)?;
            let ms = following.take_off.ms;
            self.trips.push(Trip {
                take_off_ms: ms,
                end,
                flown: following.flown,
            });
            (self.previous, self.from, self.following) = (Some(ms), from, None);
        }
        let Some(this) = self.window.get(self.from)? else {
            return Ok(false);
        };
        if self
            .previous
            .is_none_or(|previous| this.ms - previous >= CLIMB_MS)
            && self.window.takes_off(self.from)?
        {
            self.following = Some(Following::new(this, self.from));
        } else {
            self.from += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::Reading;

    /// Points every 10 s along a parallel, from (minute, altitude in feet or -1 on the ground, degrees of longitude).
    fn flight(legs: &[(i64, f64, f64)]) -> Vec<Point> {
        let mut points = Vec::new();
        for pair in legs.windows(2) {
            let ((start, a, x), (end, b, y)) = (pair[0], pair[1]);
            for ms in (start * 60_000..end * 60_000).step_by(10_000) {
                let t = (ms - start * 60_000) as f64 / ((end - start) * 60_000) as f64;
                points.push(Point {
                    ms,
                    lat: 0.0,
                    lon: x + t * (y - x),
                    on_ground: a < 0.0,
                    pressure_altitude: (a >= 0.0).then_some((a + t * (b - a)) as f32).into(),
                    geometric_altitude: Reading::NONE,
                    ground_speed: Reading::NONE,
                    track: Some(90.0).into(),
                    vertical_rate: Reading::NONE,
                    callsign: 0,
                });
            }
        }
        points
    }

    fn trips(points: &[Point], at_once: usize) -> Vec<Trip> {
        let mut follower = Follower::default();
        points
            .chunks(at_once)
            .for_each(|points| follower.add(points));
        follower.end()
    }

    const DEGREE: f64 = 111.195;

    #[test]
    fn a_trip_goes_from_its_take_off_to_its_landing() {
        let there = [
            (0, -1.0, 0.0),
            (5, 0.0, 0.0),
            (20, 30_000.0, 2.0),
            (80, 30_000.0, 9.0),
            (100, 0.0, 11.0),
            (101, -1.0, 11.0),
            (102, -1.0, 11.0),
        ];
        let trip = trips(&flight(&there), 1000)[0];
        assert_eq!(trip.take_off_ms, 300_000);
        assert!(
            (trip.end.unwrap().length - 11.0 * DEGREE).abs() < 1.0,
            "{trip:?}"
        );
        assert_eq!(trips(&flight(&there), 1000), trips(&flight(&there), 1));
    }

    #[test]
    fn a_trip_may_end_out_of_sight() {
        let coming_down = [
            (0, 0.0, 0.0),
            (20, 30_000.0, 2.0),
            (80, 30_000.0, 9.0),
            (100, 2_000.0, 11.0),
            (101, 0.0, 11.1),
        ];
        let points = flight(&coming_down[..4]);
        let trip = trips(&points, 7)[0];
        assert!(
            (trip.end.unwrap().length - 11.0 * DEGREE - 11.6).abs() < 4.0,
            "{trip:?}"
        );
        let cruising = flight(&coming_down[..3]);
        let trip = trips(&cruising, 7)[0];
        assert!(
            trip.end.is_none() && (trip.flown - 9.0 * DEGREE).abs() < 3.0,
            "{trip:?}"
        );
        // A silence over an ocean is flown across.
        let hole: Vec<Point> = points
            .into_iter()
            .filter(|p| !(30 * 60_000..70 * 60_000).contains(&p.ms))
            .collect();
        assert_eq!(trips(&hole, 7).len(), 1);
    }

    #[test]
    fn a_flight_that_stays_low_is_no_trip() {
        assert!(
            trips(
                &flight(&[
                    (0, -1.0, 0.0),
                    (5, 0.0, 0.0),
                    (30, 3_000.0, 1.0),
                    (60, 0.0, 0.0),
                    (61, -1.0, 0.0),
                    (62, -1.0, 0.0)
                ]),
                50
            )
            .is_empty()
        );
    }

    /// Points from (seconds, altitude in feet or -1 on the ground or not a number if unknown, degrees of longitude).
    fn seen(points: &[(i64, f64, f64)]) -> Vec<Seen> {
        let one = |(seconds, feet, lon): &(i64, f64, f64)| Seen {
            ms: seconds * 1000,
            at: LatLon {
                lat: 0.0,
                lon: *lon,
            },
            altitude: Some(*feet).filter(|feet| *feet >= 0.0),
            ground: *feet == -1.0,
            track: Some(90.0),
        };
        points.iter().map(one).collect()
    }

    fn window(points: &[(i64, f64, f64)]) -> Window {
        Window {
            seen: seen(points).into(),
            ended: true,
            ..Window::default()
        }
    }

    const GROUND: f64 = -1.0;
    const UNKNOWN: f64 = f64::NAN;

    #[test]
    fn a_take_off_is_low_from_the_ground_or_a_silence_and_soon_high() {
        let takes_off = |points: &[(i64, f64)], index| {
            let points: Vec<_> = points.iter().map(|(s, feet)| (*s, *feet, 0.0)).collect();
            window(&points).takes_off(index).ok().unwrap()
        };
        // From the ground less than 3 minutes before.
        let from = |seconds, feet| takes_off(&[(10, GROUND), (seconds, feet), (300, 7_000.0)], 1);
        assert!(from(100, 0.0) && from(190, 0.0) && !from(195, 0.0));
        // As much higher at the end as it began above 2 500 ft: Denver, at 5 400 ft.
        let high = |low, feet| takes_off(&[(10, GROUND), (100, low), (300, feet)], 1);
        assert!(high(2_500.0, 6_001.0) && !high(2_500.0, 6_000.0));
        assert!(high(5_500.0, 9_001.0) && !high(5_500.0, 9_000.0));
        assert!(high(15_000.0, 18_501.0) && !high(15_001.0, 30_000.0));
        assert!(!from(100, UNKNOWN) && !from(100, GROUND));
        // From a silence of more than 10 minutes, or the first seen.
        let after = |seconds| takes_off(&[(300, 5_000.0), (seconds, 0.0), (1_000, 7_000.0)], 1);
        assert!(after(901) && !after(900) && !after(600));
        let first = |low| takes_off(&[(300, low), (400, 20_000.0)], 0);
        assert!(first(2_500.0) && !first(2_501.0));
        assert!(takes_off(&[(300, 0.0), (400, 7_000.0)], 0));
        // Above 6 000 ft in 20 minutes, without landing.
        let then = |seconds, feet| takes_off(&[(50, GROUND), (100, 0.0), (seconds, feet)], 1);
        assert!(then(1_300, 6_001.0) && !then(1_301, 6_001.0));
        assert!(!then(1_300, 6_000.0));
        assert!(!takes_off(&[(100, 0.0), (200, GROUND), (300, 7_000.0)], 0));
    }

    #[test]
    fn an_aircraft_climbs_again_by_its_altitude_or_by_a_take_off() {
        let climbs = |points: &[(i64, f64)], index| {
            let points: Vec<_> = points.iter().map(|(s, feet)| (*s, *feet, 0.0)).collect();
            window(&points).climbs_again(index).ok().unwrap()
        };
        // By 3 000 ft in 10 minutes.
        assert!(climbs(&[(1_000, 5_000.0), (1_600, 8_000.0)], 0));
        assert!(!climbs(&[(1_000, 5_000.0), (1_601, 8_000.0)], 0));
        assert!(!climbs(&[(1_000, 5_000.0), (1_600, 7_999.0)], 0));
        // What went before does not count.
        assert!(!climbs(
            &[(900, 20_000.0), (1_000, 5_000.0), (1_100, 5_000.0)],
            1
        ));
        // By a take-off seen without another break.
        let parked = |until| {
            [
                (1_000, GROUND),
                (until, GROUND),
                (until + 100, 0.0),
                (until + 200, 7_000.0),
            ]
        };
        assert!(climbs(&parked(1_300), 0) && !climbs(&parked(1_301), 0));
    }

    #[test]
    fn a_trip_is_followed_to_its_end_or_to_a_break() {
        // The end, in seconds and in degrees, the point where the next take-off is sought, and the degrees flown.
        let follow = |points: &[(i64, f64, f64)]| {
            let window = window(points);
            let mut following = Following::new(window.seen[0], 0);
            let (end, next) = following.follow(&window).ok().unwrap();
            let degrees = |km: f64| (km / DEGREE * 100.0).round() / 100.0;
            let end = end.map(|end| (end.ms / 1000, degrees(end.length)));
            (end, next, degrees(following.flown))
        };
        let start = (0, 0.0, 0.0);
        // On the ground again; after 10 minutes, it is a break.
        assert_eq!(
            follow(&[start, (60, GROUND, 0.1)]),
            (Some((60, 0.1)), 2, 0.0)
        );
        assert_eq!(
            follow(&[start, (600, GROUND, 0.1)]),
            (Some((600, 0.1)), 2, 0.0)
        );
        assert_eq!(follow(&[start, (601, GROUND, 0.1)]), (None, 1, 0.0));
        // A gap is a break over 5 minutes.
        assert_eq!(follow(&[start, (300, 500.0, 0.0)]), (None, 2, 0.0));
        assert_eq!(follow(&[start, (301, 500.0, 0.0)]), (None, 1, 0.0));
        // A move too fast is passed over, unless half an hour went by.
        let wrong = [start, (60, 9_000.0, 5.0), (120, 9_000.0, 0.2)];
        assert_eq!(follow(&wrong), (None, 3, 0.2));
        assert_eq!(follow(&[start, (1_799, 9_000.0, 9.0)]), (None, 2, 0.0));
        assert_eq!(follow(&[start, (1_800, 9_000.0, 9.0)]), (None, 1, 0.0));
        // A cruise goes on across a break.
        let cruise = [start, (200, 20_000.0, 0.3), (1_200, 20_000.0, 2.1)];
        assert_eq!(follow(&cruise), (None, 3, 2.1));
        // A stop out of sight: slow, low and climbing again.
        let stop = |feet, lon, climb| {
            follow(&[
                start,
                (100, 3_000.0, 0.0),
                (500, feet, lon),
                (600, feet + climb, lon),
            ])
        };
        assert_eq!(stop(2_000.0, 0.1, 3_000.0), (Some((500, 0.1)), 2, 0.0));
        assert_eq!(stop(2_000.0, 0.1, 100.0), (None, 2, 0.0));
        assert_eq!(stop(2_000.0, 0.4, 3_000.0), (None, 2, 0.0));
        assert_eq!(stop(10_000.0, 0.1, 3_000.0), (None, 2, 0.0));
        let parked = [
            start,
            (100, 3_000.0, 0.0),
            (800, GROUND, 0.1),
            (900, 0.0, 0.1),
            (1_000, 7_000.0, 0.1),
        ];
        assert_eq!(follow(&parked), (Some((800, 0.1)), 2, 0.0));
    }

    #[test]
    fn a_break_is_flown_across_from_high_at_the_speed_of_an_airliner() {
        let is_bridged = |before, then, speed| {
            let [before, then] = [before, then].map(|feet| seen(&[(0, feet, 0.0)])[0]);
            Following::new(before, 0).is_bridged(then, speed)
        };
        assert!(is_bridged(20_000.0, 20_000.0, 0.2) && is_bridged(15_000.0, 20_000.0, 0.2));
        assert!(is_bridged(20_000.0, 5_000.0, 0.2) && is_bridged(10_000.0, 10_000.0, 0.2));
        assert!(!is_bridged(9_999.0, 20_000.0, 0.2) && !is_bridged(9_999.0, 5_000.0, 0.2));
        assert!(!is_bridged(UNKNOWN, 20_000.0, 0.2) && !is_bridged(20_000.0, UNKNOWN, 0.2));
        // From 200 to 650 kt.
        assert!(!is_bridged(20_000.0, 20_000.0, 0.102) && is_bridged(20_000.0, 20_000.0, 0.104));
        assert!(is_bridged(20_000.0, 20_000.0, 0.333) && !is_bridged(20_000.0, 20_000.0, 0.336));
        let on_ground = Seen {
            ground: true,
            ..seen(&[(0, 5_000.0, 0.0)])[0]
        };
        let before = seen(&[(0, 20_000.0, 0.0)])[0];
        assert!(!Following::new(before, 0).is_bridged(on_ground, 0.2));
    }

    #[test]
    fn a_descent_is_low_far_below_the_top_and_goes_on() {
        let descends = |top, earlier, last| {
            let [earlier, last] = [earlier, last].map(|feet| seen(&[(0, feet, 0.0)])[0]);
            let mut following = Following::new(last, 0);
            (following.top, following.earlier) = (top, Some(earlier));
            following.descended().is_some()
        };
        assert!(descends(30_000.0, 9_000.0, 6_000.0));
        assert!(!descends(30_000.0, 20_000.0, 10_000.0));
        assert!(descends(11_000.0, 9_000.0, 6_000.0) && !descends(10_000.0, 9_000.0, 6_000.0));
        assert!(!descends(30_000.0, 6_000.0, 6_000.0));
    }

    #[test]
    fn points_given_one_by_one_give_the_same_trips_and_are_soon_forgotten() {
        let point = |(seconds, feet): &(i64, f64)| Point {
            ms: seconds * 1000,
            lon: *seconds as f64 * 1e-3,
            on_ground: *feet == GROUND,
            pressure_altitude: Some(*feet as f32).filter(|feet| *feet >= 0.0).into(),
            ..flight(&[(0, 0.0, 0.0), (1, 0.0, 0.0)])[0]
        };
        let both = |points: &[(i64, f64)]| {
            let points: Vec<Point> = points.iter().map(point).collect();
            let found = trips(&points, 1);
            assert_eq!(found, trips(&points, 1_000));
            found
                .iter()
                .map(|trip| trip.take_off_ms / 1000)
                .collect::<Vec<_>>()
        };
        // The ground 3 minutes before, behind another point, while the climb takes longer.
        let slow = [
            (10, GROUND),
            (100, UNKNOWN),
            (190, 0.0),
            (400, 2_000.0),
            (600, 4_000.0),
            (800, 7_000.0),
        ];
        assert_eq!(both(&slow), [190]);
        // The same, once older points are forgotten.
        let parked = [0, 100, 200, 300, 400].map(|seconds| (seconds, GROUND));
        let later = slow.map(|(seconds, feet)| (seconds + 1_000, feet));
        assert_eq!(both(&[&parked[..], &later[..]].concat()), [1_190]);
        // Neither the ground nor a silence before, but 5 minutes.
        let low = [
            (10, 5_000.0),
            (310, 1_000.0),
            (400, 4_000.0),
            (600, 4_000.0),
            (700, 7_000.0),
        ];
        assert!(both(&low).is_empty());
        // Another take-off counts 20 minutes after the first.
        let again = |seconds| {
            both(&[
                (100, 0.0),
                (300, 7_000.0),
                (500, 1_000.0),
                (700, GROUND),
                (900, GROUND),
                (1_200, GROUND),
                (seconds, 0.0),
                (seconds + 200, 7_000.0),
            ])
        };
        assert_eq!(again(1_299), [100]);
        assert_eq!(again(1_300), [100, 1_300]);
        // The memory is that of a few minutes.
        let mut follower = Follower::default();
        for point in flight(&[(0, 0.0, 0.0), (20, 30_000.0, 2.0), (80, 30_000.0, 9.0)]) {
            follower.add(&[point]);
        }
        assert!(follower.window.seen.len() <= 20);
    }

    #[test]
    fn a_long_silence_changes_nothing_but_the_memory() {
        // Lost high and seen again across an ocean, lost in a descent, lost after a take-off, lost on the ground; then a
        // flight of the next day, and one that never took off high.
        let days = [
            flight(&[
                (0, -1.0, 0.0),
                (5, 0.0, 0.0),
                (20, 35_000.0, 2.0),
                (60, 35_000.0, 7.0),
            ]),
            flight(&[(300, 35_000.0, 37.0), (320, 5_000.0, 39.0)]),
            flight(&[(900, -1.0, 40.0), (905, 0.0, 40.0), (912, 5_000.0, 41.0)]),
            flight(&[
                (1_500, 500.0, 41.0),
                (1_530, 9_000.0, 43.0),
                (1_560, 0.0, 45.0),
            ]),
            flight(&[
                (2_000, -1.0, 45.0),
                (2_010, 0.0, 45.0),
                (2_030, 20_000.0, 47.0),
            ]),
        ];
        for first in 0..days.len() {
            let mut awake = Follower::default();
            let mut resting = Follower::default();
            for points in &days[first..] {
                awake.add(points);
                resting.add(points);
                let last = points[points.len() - 1].ms;
                // Too soon to rest, then not.
                resting.rest(last + 60_000);
                assert!(!resting.window.silent);
                resting.rest(last + 1_300_000);
                assert_eq!(resting.window.seen.len(), 1);
            }
            let trips = resting.end();
            assert!(!trips.is_empty());
            assert_eq!(trips, awake.end());
        }
    }
}
