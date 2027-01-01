//! The sound of a segment heard on the ground (D29 vol. 2, chapter 4; `docs/METHOD.md`, section 8).

use std::f32::consts::{LN_10, PI};

use libm::{acos, cos, hypot, log, sin};

use crate::air::{Weather, ZERO_CELSIUS_K, saturation};
use crate::anp::{Aircraft, Curve, Mounting, Spectrum};
use crate::math::{atan2, exp, log10};
use crate::path::{Run, Segment};

/// The distances of the noise tables, 200 to 25 000 ft, in metres.
const DISTANCES: [f64; 10] = [
    60.96, 121.92, 192.024, 304.8, 609.6, 1_219.2, 1_920.24, 3_048.0, 4_876.8, 7_620.0,
];
/// No sound is read nearer, in metres.
const NEAREST_M: f32 = 30.0;
/// The speed the SEL of the tables are given for, 160 kt, in m/s.
const REFERENCE_SPEED: f32 = 82.31;
const LEAST_FRACTION: f32 = 1e-15;
/// Behind a take-off, the directivity fades beyond this distance, in metres.
const START_OF_ROLL_M: f32 = 762.0;

/// Relative to that of 0 dB.
#[inline(always)]
pub fn energy(decibels: f32) -> f32 {
    exp(decibels * (LN_10 / 10.0))
}

/// A noise table: linear in the logarithm of the distance, extended beyond the last ones. A line, whose slope changes at
/// each distance between the first and the last: read so, by a sum, it needs no search.
struct Table {
    /// The level at 1 m of the first line, and its slope.
    origin: f32,
    slope: f32,
    changes: [f32; 8],
}

impl Table {
    fn new(curve: &Curve, logs: &[f64; 10]) -> Self {
        let slopes: [f64; 9] =
            std::array::from_fn(|i| (curve[i + 1] - curve[i]) / (logs[i + 1] - logs[i]));
        Self {
            origin: (curve[0] - slopes[0] * logs[0]) as f32,
            slope: slopes[0] as f32,
            changes: std::array::from_fn(|i| (slopes[i + 1] - slopes[i]) as f32),
        }
    }
}

/// Where the tables are read: the logarithm of the distance, and how far it is beyond that of each change of slope.
#[derive(Clone, Copy)]
struct Reading {
    log: f32,
    beyond: [f32; 8],
}

impl Reading {
    /// At a distance given by its square.
    #[inline(always)]
    fn at(square: f32, changes: &[f32; 8]) -> Self {
        Self::at_log(log10(max(square, NEAREST_M * NEAREST_M)) / 2.0, changes)
    }

    #[inline(always)]
    fn at_log(log: f32, changes: &[f32; 8]) -> Self {
        Self {
            log,
            beyond: changes.map(|change| max(log - change, 0.0)),
        }
    }

    #[inline(always)]
    fn of(&self, table: &Table) -> f32 {
        let mut level = table.origin + table.slope * self.log;
        for i in 0..8 {
            level += table.changes[i] * self.beyond[i];
        }
        level
    }
}

/// Of two numbers: unlike that of the standard library, it does not look for what is not a number, which costs.
#[inline(always)]
pub fn max(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

#[inline(always)]
fn min(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// An angle, by its sine and its cosine.
#[derive(Clone, Copy)]
struct Angle(f32, f32);

impl Angle {
    const FLAT: Self = Self(0.0, 1.0);

    #[inline(always)]
    fn rising(height: f32, away: f32) -> Self {
        let distance = (height * height + away * away).sqrt();
        Self(height / distance, away / distance).or_flat(distance == 0.0)
    }

    #[inline(always)]
    fn or_flat(self, is_flat: bool) -> Self {
        Self(
            if is_flat { Self::FLAT.0 } else { self.0 },
            if is_flat { Self::FLAT.1 } else { self.1 },
        )
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        Self(
            self.0 * other.1 + self.1 * other.0,
            self.1 * other.1 - self.0 * other.0,
        )
    }
}

/// What the place of the engines changes at a depression angle, in dB: a, b and c of D29 § 4.5.3.
struct Installation {
    a: f32,
    b: f32,
    c: f32,
}

impl Installation {
    fn of(mounting: Mounting) -> Self {
        let (a, b, c) = match mounting {
            Mounting::Wing => (0.0039, 0.062, 0.8786),
            Mounting::Fuselage => (0.1225, 0.329, 1.0),
            // Nothing.
            Mounting::Propeller => (1.0, 0.0, 1.0),
        };
        Self { a, b, c }
    }

    /// No angle adds more: the spread is never over 1, the pattern never under the least of c and 1.
    fn most(&self) -> f64 {
        -10.0 * libm::log10(f64::from(min(self.c, 1.0)))
    }

    #[inline(always)]
    fn at(&self, depression: Angle) -> f32 {
        let Angle(sine, cosine) = depression.or_flat(depression.0 < 0.0);
        let (double_sine, double_cosine) = (2.0 * sine * cosine, cosine * cosine - sine * sine);
        let spread = self.a * cosine * cosine + sine * sine;
        let pattern = self.c * double_sine * double_sine + double_cosine * double_cosine;
        10.0 * (self.b * log10(spread) - log10(pattern))
    }
}

/// What the ground takes from a sound that comes low, at an elevation and a distance along the ground, in dB
/// (D29 § 4.5.4).
#[inline(always)]
fn attenuation(elevation: Angle, away: f32) -> f32 {
    let elevation = atan2(elevation.0, elevation.1).to_degrees();
    let near = 1.089 * (1.0 - exp(-0.00274 * away));
    let near = if away <= 914.0 { near } else { 1.0 };
    let low = 1.137 - 0.0229 * elevation + 9.72 * exp(-0.142 * elevation);
    let low = if elevation <= 50.0 { low } else { 0.0 };
    near * low
}

/// What the directivity of the engines changes behind a take-off, in dB, by the angle from the nose, in degrees
/// (D29 § 4.5.7).
fn start_of_roll(is_jet: bool, azimuth: f64) -> f64 {
    if is_jet {
        let radians = azimuth.to_radians();
        let ln = log(radians);
        return 2329.44 - 8.0573 * azimuth + 11.51 * libm::exp(radians)
            - 3.4601 * azimuth / ln
            - 17_403_338.3 * ln / (azimuth * azimuth);
    }
    const PROPELLER: [f64; 8] = [
        -34_643.898,
        30_722_162.0,
        -11_491_573_931.0,
        2.349_285_67e12,
        -2.835_844_42e14,
        2.022_715_04e16,
        -7.900_844_71e17,
        1.305_068_72e19,
    ];
    PROPELLER.iter().rev().fold(0.0, |sum, c| sum / azimuth + c)
}

/// The most `start_of_roll` adds, in dB: its peaks are 0.99 and 1.96.
fn most_behind(is_jet: bool) -> f64 {
    if is_jet { 1.0 } else { 2.0 }
}

/// What is heard of a segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    /// The highest level, in dB(A).
    pub level: f32,
    /// Relative to that of 0 dB(A) during a second.
    pub energy: f64,
    /// When it is the loudest, and how far it is then, in metres.
    pub ms: i64,
    pub distance: f64,
}

/// Places side by side to the east, on the ground.
pub struct Row<'a> {
    /// The number of the first one along a line of places, which begins there from the first end of the segment, and the way
    /// from one to the next, in metres: what a place hears does not depend on the first one.
    pub first: usize,
    pub east: f32,
    pub north: f32,
    pub side: f32,
    /// The altitude of the first end, and those of the places, in metres.
    pub from: f32,
    pub grounds: &'a [f32],
    /// What the air adds to a level at each place, in dB.
    pub gains: &'a [f32],
}

impl Row<'_> {
    /// From the first end of the segment, in metres to the east, to the north and up.
    #[inline(always)]
    fn place(&self, i: usize) -> [f32; 3] {
        // Signed, which processors convert several at once.
        let east = self.east + (self.first + i) as i32 as f32 * self.side;
        [east, self.north, self.grounds[i] - self.from]
    }
}

/// A segment made ready to be heard. Seven digits are enough: its places are some kilometres apart, so that they are right to
/// a centimetre.
pub struct Source {
    /// The way from its first end to the second, in metres.
    way: [f32; 3],
    length: f32,
    /// Without a length, 0, as `per_metre`.
    unit: [f32; 3],
    per_metre: f32,
    /// Its direction along the ground, 0 and 0 for a vertical one; the cosine of its slope, 1 without a length; its
    /// inverse, 1 for a vertical one.
    ground: [f32; 2],
    cosine: f32,
    per_cosine: f32,
    is_vertical: bool,
    lamax: [Table; 2],
    sel: [Table; 2],
    /// The logarithms of the distances where the slope of the tables changes.
    logs: [f32; 8],
    /// The thrust of the first end, and how much its square and that of the speed change to the second.
    thrust: f32,
    thrust_change: f32,
    speed_change: f32,
    /// The sum of the thrusts of the ends; 0 if they are the same.
    thrusts: f32,
    speeds: [f32; 2],
    /// What its speed adds to the SEL of the second end over that of the first, in dB.
    slower: f32,
    turns: bool,
    run: Option<Run>,
    bank: Angle,
    installation: Installation,
    is_jet: bool,
    ms: [i64; 2],
}

impl Source {
    /// Takes what the air of the hour adds to the levels of each end, at the distances of the tables.
    pub fn new(segment: &Segment, aircraft: &Aircraft, added: [&Curve; 2]) -> Self {
        let [a, b] = segment.places;
        let way = [
            b.at.east - a.at.east,
            b.at.north - a.at.north,
            b.altitude - a.altitude,
        ];
        let inverse = |x: f64| if x == 0.0 { 0.0 } else { 1.0 / x };
        let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
        let flat = hypot(way[0], way[1]);
        let is_vertical = flat == 0.0;
        let logs = DISTANCES.map(libm::log10);
        let tables = |of: fn(&crate::source::Level) -> &Curve| {
            [0, 1].map(|end| {
                let curve = of(&segment.emissions[end].level);
                Table::new(&std::array::from_fn(|i| curve[i] + added[end][i]), &logs)
            })
        };
        let thrusts = segment.emissions.map(|end| end.level.thrust);
        let speeds = segment.emissions.map(|end| end.speed);
        let square_change = |[a, b]: [f64; 2]| (b * b - a * a) as f32;
        Self {
            way: way.map(|w| w as f32),
            length: length as f32,
            unit: way.map(|w| (w * inverse(length)) as f32),
            per_metre: inverse(length) as f32,
            ground: [way[0], way[1]].map(|w| (w * inverse(flat)) as f32),
            cosine: if length == 0.0 {
                1.0
            } else {
                (flat / length) as f32
            },
            per_cosine: if is_vertical {
                1.0
            } else {
                (length / flat) as f32
            },
            is_vertical,
            lamax: tables(|level| &level.lamax),
            sel: tables(|level| &level.sel),
            logs: std::array::from_fn(|i| logs[i + 1] as f32),
            thrust: thrusts[0] as f32,
            thrust_change: square_change(thrusts),
            speed_change: square_change(speeds),
            thrusts: if thrusts[0] == thrusts[1] {
                0.0
            } else {
                (thrusts[0] + thrusts[1]) as f32
            },
            speeds: speeds.map(|speed| speed as f32),
            slower: (10.0 * libm::log10(speeds[0] / speeds[1])) as f32,
            turns: segment.turns(),
            run: segment.run,
            bank: if is_vertical {
                Angle::FLAT
            } else {
                Angle(sin(segment.bank) as f32, cos(segment.bank) as f32)
            },
            installation: Installation::of(aircraft.mounting),
            is_jet: aircraft.is_jet,
            ms: [a.ms, b.ms],
        }
    }

    /// Its numbers and its kind, as `Segment` has them in `exposure/gpu.cl`.
    pub fn packed(&self) -> ([f32; 64], u32) {
        let mut numbers = Vec::with_capacity(64);
        numbers.extend(self.way);
        numbers.push(self.length);
        numbers.extend(self.unit);
        numbers.push(self.per_metre);
        numbers.extend(self.ground);
        numbers.extend([self.cosine, self.per_cosine]);
        for table in self.lamax.iter().chain(&self.sel) {
            numbers.extend([table.origin, table.slope]);
            numbers.extend(table.changes);
        }
        numbers.extend([self.thrust, self.thrust_change, self.speed_change]);
        numbers.push(self.thrusts);
        numbers.extend(self.speeds);
        numbers.extend([self.slower, self.bank.0, self.bank.1]);
        let Installation { a, b, c } = self.installation;
        numbers.extend([a, b, c]);
        let kinds = [
            self.is_vertical,
            self.turns,
            self.is_jet,
            self.run == Some(Run::TakeOff),
            self.run == Some(Run::Landing),
        ];
        let kind = (0..).zip(kinds).map(|(bit, is)| u32::from(is) << bit).sum();
        (numbers.try_into().expect("64 numbers"), kind)
    }

    /// The logarithms of the distances where the slope of the tables changes.
    pub fn changes() -> [f32; 8] {
        std::array::from_fn(|i| libm::log10(DISTANCES[i + 1]) as f32)
    }

    /// The distance beyond which no place hears a level, in metres, where the air adds `gain` at most. The ground only
    /// takes away.
    pub fn reach(&self, level: f64, gain: f64) -> f64 {
        /// Over what the rounded functions are wrong by, in dB.
        const MARGIN: f32 = 1e-3;
        let behind = if self.run == Some(Run::TakeOff) {
            most_behind(self.is_jet)
        } else {
            0.0
        };
        let level = (level - gain - self.installation.most() - behind) as f32 - MARGIN;
        let end = f64::from(*self.logs.last().unwrap());
        let mut reach: f64 = 0.0;
        for table in &self.lamax {
            let slope = f64::from(table.slope + table.changes.iter().sum::<f32>());
            if slope >= 0.0 {
                return f64::INFINITY;
            }
            let at = |log: f32| Reading::at_log(log, &self.logs).of(table);
            // Between two of these distances, the level is between those there.
            let last = self.logs.iter().rposition(|log| at(*log) >= level);
            let log = match last {
                Some(7) => end + f64::from(level - at(self.logs[7])) / slope,
                Some(i) => f64::from(self.logs[i + 1]),
                None => f64::from(self.logs[0]),
            };
            reach = reach.max(libm::exp10(log));
        }
        reach
    }

    /// The levels heard along a row, in dB(A), and the energies, relative to that of 0 dB(A) during a second. Without
    /// `ENERGY`, the levels alone are found.
    ///
    /// The compiler computes several places at once as long as `along` has no branch that depends on the place and
    /// calls nothing that is not inlined: both sides of a choice are computed, then one is kept.
    pub fn hear<const ENERGY: bool>(&self, row: &Row, levels: &mut [f32], energies: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has these instructions.
            return unsafe { self.hear_by_eight::<ENERGY>(row, levels, energies) };
        }
        self.hear_all::<ENERGY>(row, levels, energies);
    }

    /// The same operations, eight places at once: the same bits.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn hear_by_eight<const ENERGY: bool>(
        &self,
        row: &Row,
        levels: &mut [f32],
        energies: &mut [f32],
    ) {
        self.hear_all::<ENERGY>(row, levels, energies);
    }

    #[inline(always)]
    fn hear_all<const ENERGY: bool>(&self, row: &Row, levels: &mut [f32], energies: &mut [f32]) {
        let count = levels.len();
        // Checked once, not at each place.
        let row = Row {
            grounds: &row.grounds[..count],
            gains: &row.gains[..count],
            ..*row
        };
        let energies = &mut energies[..if ENERGY { count } else { 0 }];
        let mut keep = |i: usize, (level, energy): (f32, f32)| {
            levels[i] = level;
            if ENERGY {
                energies[i] = energy;
            }
        };
        for i in 0..count {
            keep(i, self.along::<ENERGY>(row.place(i), row.gains[i]));
        }
        if self.run.is_some() {
            for i in 0..count {
                if let Some(heard) = self.beside::<ENERGY>(row.place(i), row.gains[i]) {
                    keep(i, heard);
                }
            }
        }
        if self.length == 0.0 {
            energies.fill(0.0);
        }
    }

    /// What is heard at one place, given from the first end, in metres to the east, to the north and up; `gain` is that
    /// of the air there, in dB.
    pub fn heard(&self, place: [f64; 3], gain: f32) -> Heard {
        let place = place.map(|metres| metres as f32);
        let [east, north, up] = place;
        let row = Row {
            first: 0,
            east,
            north,
            side: 0.0,
            from: 0.0,
            grounds: &[up],
            gains: &[gain],
        };
        let (mut level, mut energy) = ([0.0], [0.0]);
        self.hear::<true>(&row, &mut level, &mut energy);
        let share = (self.before(place) * self.per_metre).clamp(0.0, 1.0);
        let [east, north, up] = [0, 1, 2].map(|i| f64::from(place[i] - share * self.way[i]));
        Heard {
            level: level[0],
            energy: f64::from(energy[0]),
            ms: self.ms[0] + ((self.ms[1] - self.ms[0]) as f64 * f64::from(share)).round() as i64,
            distance: hypot(hypot(east, north), up),
        }
    }

    /// How far along the line of the segment the point nearest to a place is, from the first end.
    #[inline(always)]
    fn before(&self, place: [f32; 3]) -> f32 {
        place[0] * self.unit[0] + place[1] * self.unit[1] + place[2] * self.unit[2]
    }

    #[inline(always)]
    fn along<const ENERGY: bool>(&self, place: [f32; 3], gain: f32) -> (f32, f32) {
        let [east, north, up] = place;
        let along = self.before(place);
        let nearest = min(max(along, 0.0), self.length);
        let beyond = along - nearest;
        let is_abreast = beyond == 0.0;
        // Its height over the place, from the altitude of the second end itself where that is the nearest: a rounding
        // would otherwise say which is higher.
        let climbed = self.unit[2] * nearest;
        let height = if along >= self.length {
            self.way[2]
        } else {
            climbed
        } - up;
        let above = max(height, 0.0);
        let to_nearest = {
            let x = east - self.unit[0] * nearest;
            let y = north - self.unit[1] * nearest;
            (x * x + y * y).sqrt()
        };
        // Square to the line, the place is that far to the left, and the line that far above, or below: it may meet the
        // ground before the point of it nearest to the place.
        let side = self.ground[0] * north - self.ground[1] * east;
        let ahead = self.ground[0] * east + self.ground[1] * north;
        let over = ahead * self.unit[2] - up * self.cosine;
        let away = if self.is_vertical {
            to_nearest
        } else {
            side.abs()
        };
        let across2 = away * away + over * over;
        let foot = if self.is_vertical { above } else { over };
        let angle = Angle::rising(foot, away).or_flat(height < 0.0);
        let lost = |height: f32, away: f32| {
            let sine = if is_abreast { angle.0 } else { height };
            let cosine = if is_abreast { angle.1 } else { away };
            attenuation(Angle(sine, cosine), away)
        };
        // In a turn to the right, the left side sees the aircraft from below.
        let bank = if side > 0.0 {
            self.bank.0
        } else {
            -self.bank.0
        };
        let gain = gain + self.installation.at(angle.plus(Angle(bank, self.bank.1)));
        let level = gain - lost(above, if is_abreast { away } else { to_nearest });
        let energy = if ENERGY {
            gain - lost(above * self.per_cosine, away)
        } else {
            0.0
        };
        self.read::<ENERGY>(along, across2 + beyond * beyond, across2, [level, energy])
    }

    /// Behind the start of a take-off or ahead of the end of a landing: as if to the side of that end.
    fn beside<const ENERGY: bool>(&self, place: [f32; 3], gain: f32) -> Option<(f32, f32)> {
        let along = self.before(place);
        let (end, [east, north, up]) = match self.run? {
            Run::TakeOff if along < 0.0 => (0.0, place),
            Run::Landing if along > self.length => {
                (self.length, [0, 1, 2].map(|i| place[i] - self.way[i]))
            }
            _ => return None,
        };
        let distance = (east * east + north * north + up * up)
            .sqrt()
            .max(NEAREST_M);
        let away = (distance * distance - up * up).max(0.0).sqrt();
        let angle = Angle::rising((-up).max(0.0), away);
        let behind = if self.run == Some(Run::TakeOff) {
            let cosine = f64::from(along / distance);
            let azimuth = acos(cosine.clamp(-1.0, 1.0)).to_degrees();
            start_of_roll(self.is_jet, azimuth) as f32 * (START_OF_ROLL_M / distance).min(1.0)
        } else {
            0.0
        };
        let shift = gain + self.installation.at(angle) - attenuation(angle, away) + behind;
        let square = distance * distance;
        Some(self.read::<ENERGY>(end, square, square, [shift, shift]))
    }

    /// Reads the level at the distance of the nearest point, and the energy at that of the line, both shifted. The
    /// distances are given by their squares.
    #[inline(always)]
    fn read<const ENERGY: bool>(
        &self,
        along: f32,
        distance2: f32,
        across2: f32,
        shifts: [f32; 2],
    ) -> (f32, f32) {
        let position = min(max(along * self.per_metre, 0.0), 1.0);
        // Their squares change evenly along a segment (D29 eq. 4-3, 4-4).
        // A rounding may bring the sum under 0 where the second is small.
        let root = |from: f32, change: f32| max(from * from + position * change, 0.0).sqrt();
        // How far the thrust is from that of the first end to that of the second. Their difference is not taken, which
        // rounding would spoil when they are close.
        let thrust = root(self.thrust, self.thrust_change) + self.thrust;
        let weight = position * self.thrusts / max(thrust, f32::MIN_POSITIVE);
        let weight = min(weight, 1.0);
        let between = |[one, two]: [f32; 2], weight: f32| one + weight * (two - one);

        let reading = Reading::at(distance2, &self.logs);
        let lamax = [reading.of(&self.lamax[0]), reading.of(&self.lamax[1])];
        let level = if self.turns {
            min(lamax[0], lamax[1])
        } else {
            between(lamax, weight)
        } + shifts[0];
        if !ENERGY {
            return (level, 0.0);
        }

        let reading = Reading::at(across2, &self.logs);
        let lamax = [reading.of(&self.lamax[0]), reading.of(&self.lamax[1])];
        let sel = [reading.of(&self.sel[0]), reading.of(&self.sel[1])];
        // In a turn, that of the quieter end.
        let is_second = sel[1] + self.slower < sel[0];
        let quieter = if is_second { 1.0 } else { 0.0 };
        let weight = if self.turns { quieter } else { weight };
        let speed = if self.turns {
            between(self.speeds, quieter)
        } else if self.run.is_some() {
            (self.speeds[0] + self.speeds[1]) / 2.0
        } else {
            root(self.speeds[0], self.speed_change)
        };
        let sel = between(sel, weight);
        // The share of the energy of an endless line that comes from the segment (D29 § 4.5.6). The differences of two
        // arctangents and of two quotients x / (1 + x²) are taken as one: they stay right when they are close.
        let scale = 2.0 / PI * REFERENCE_SPEED * energy(sel - between(lamax, weight));
        let (from, to, span) = (
            -along / scale,
            (self.length - along) / scale,
            self.length / scale,
        );
        let quotients = span * (1.0 - from * to) / ((1.0 + from * from) * (1.0 + to * to));
        let angle = atan2(span, 1.0 + from * to);
        let fraction = max((quotients + angle) / PI, LEAST_FRACTION);
        let energy = energy(sel + shifts[1]) * (REFERENCE_SPEED / speed) * fraction;
        (level, energy)
    }
}

// The absorption of the air

/// The middles of the third octaves, in Hz.
const BANDS: [f64; 24] = [
    50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0,
    1_000.0, 1_250.0, 1_600.0, 2_000.0, 2_500.0, 3_150.0, 4_000.0, 5_000.0, 6_300.0, 8_000.0,
    10_000.0,
];
/// What the air of the noise tables absorbs, in dB per 100 m (D29 table D-1).
const TABLE_AIR: [f64; 24] = [
    0.033, 0.033, 0.033, 0.066, 0.066, 0.098, 0.131, 0.131, 0.197, 0.230, 0.295, 0.361, 0.459,
    0.590, 0.754, 0.983, 1.311, 1.705, 2.295, 3.115, 3.607, 5.246, 7.213, 9.836,
];
const A_WEIGHTING: [f64; 24] = [
    -30.2, -26.2, -22.5, -19.1, -16.1, -13.4, -10.9, -8.6, -6.6, -4.8, -3.2, -1.9, -0.8, 0.0, 0.6,
    1.0, 1.2, 1.3, 1.2, 1.0, 0.5, -0.1, -1.1, -2.5,
];
/// The spectra are given at this distance, in metres.
const SPECTRUM_M: f64 = 304.8;

/// What the air of an hour absorbs in each third octave, in dB/m (ISO 9613-1).
pub fn absorption(weather: &Weather) -> [f64; 24] {
    let kelvin = weather.celsius + ZERO_CELSIUS_K;
    let pressure = weather.pressure / 1013.25;
    let warmth = kelvin / 293.15;
    let vapour = weather.humidity * saturation(weather.celsius) / weather.pressure;
    let oxygen = pressure * (24.0 + 4.04e4 * vapour * (0.02 + vapour) / (0.391 + vapour));
    let warm = libm::exp(-4.170 * (libm::pow(warmth, -1.0 / 3.0) - 1.0));
    let nitrogen = pressure / warmth.sqrt() * (9.0 + 280.0 * vapour * warm);
    BANDS.map(|f| {
        let relaxing = 0.01275 * libm::exp(-2239.1 / kelvin) / (oxygen + f * f / oxygen)
            + 0.1068 * libm::exp(-3352.0 / kelvin) / (nitrogen + f * f / nitrogen);
        8.686 * f * f * (1.84e-11 / pressure * warmth.sqrt() + libm::pow(warmth, -2.5) * relaxing)
    })
}

/// What an air adds to the levels of a spectrum at each distance of the tables, in dB.
pub fn added(spectrum: &Spectrum, air: &[f64; 24]) -> Curve {
    DISTANCES.map(|distance| {
        let heard = |absorbed: &dyn Fn(usize) -> f64| -> f64 {
            let band = |n: usize| {
                let source = spectrum[n] + TABLE_AIR[n] / 100.0 * SPECTRUM_M;
                libm::exp10((source + A_WEIGHTING[n] - absorbed(n) * distance) / 10.0)
            };
            (0..24).map(band).sum()
        };
        10.0 * libm::log10(heard(&|n| air[n]) / heard(&|n| TABLE_AIR[n] / 100.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anp::{self, Phase};
    use crate::grid::Point;
    use crate::path::{Emission, Place};
    use crate::source::Level;

    const LEVEL: Level = Level {
        phase: Phase::Departure,
        thrust: 60_000.0,
        bank: 0.0,
        lamax: [100.0, 94.0, 90.0, 86.0, 79.0, 71.0, 65.0, 58.0, 50.0, 41.0],
        sel: [103.0, 99.0, 96.0, 93.0, 88.0, 82.0, 78.0, 73.0, 67.0, 60.0],
    };

    const AT_160_KT: Emission = Emission {
        level: LEVEL,
        speed: REFERENCE_SPEED as f64,
    };

    #[test]
    fn no_angle_adds_more_than_the_most_of_the_installation() {
        for mounting in [Mounting::Wing, Mounting::Fuselage, Mounting::Propeller] {
            let installation = Installation::of(mounting);
            let gains = (0..=900).map(|tenths| {
                let angle = (tenths as f32 / 10.0).to_radians();
                f64::from(installation.at(Angle(angle.sin(), angle.cos())))
            });
            let largest = gains.fold(f64::MIN, f64::max);
            // Never less, or cells that hear the aircraft would be passed over; hardly more, or it would be useless.
            let beyond = installation.most() - largest;
            assert!((-1e-5..0.2).contains(&beyond), "{beyond}");
        }
    }

    /// A flight to the north, from a point to another given by their distances and altitudes.
    fn source(ends: [(f64, f64); 2], emissions: [Emission; 2], run: Option<Run>) -> Source {
        let places = ends.map(|(north, altitude)| Place {
            at: Point { east: 0.0, north },
            altitude,
            height: Some(altitude),
            ms: (north / f64::from(REFERENCE_SPEED) * 1000.0) as i64,
        });
        let [first, second] = emissions;
        let segment = Segment::between((places[0], first), (places[1], second), run, None);
        let aircraft = &anp::aircraft()["A320-211"];
        Source::new(&segment, aircraft, [&[0.0; 10]; 2])
    }

    /// The same at 160 kt.
    fn heard(ends: [(f64, f64); 2], bank: f64, run: Option<Run>, place: [f64; 3]) -> Heard {
        let level = Level { bank, ..LEVEL };
        let emission = Emission { level, ..AT_160_KT };
        let from_first = [place[0], place[1] - ends[0].0, place[2] - ends[0].1];
        source(ends, [emission; 2], run).heard(from_first, 0.0)
    }

    /// The level at a distance, seen and heard at an angle, where the ground is felt over another distance.
    fn level(distance: f32, angle: Angle, away: f32) -> f32 {
        let logs = DISTANCES.map(libm::log10);
        let table = Table::new(&LEVEL.lamax, &logs);
        let changes = std::array::from_fn(|i| logs[i + 1] as f32);
        let installation = Installation::of(Mounting::Wing).at(angle);
        Reading::at(distance * distance, &changes).of(&table) + installation
            - attenuation(angle, away)
    }

    #[test]
    fn a_change_of_phase_sounds_as_the_quieter_end() {
        // The second end is louder, but so fast that its energy is lower.
        let louder = Level {
            phase: Phase::Approach,
            lamax: LEVEL.lamax.map(|level| level + 1.0),
            sel: LEVEL.sel.map(|level| level + 1.0),
            ..LEVEL
        };
        let fast = Emission {
            level: louder,
            speed: 2.0 * AT_160_KT.speed,
        };
        let hear = |emissions| {
            let ends = [(0.0, 500.0), (1_000.0, 500.0)];
            source(ends, emissions, None).heard([600.0, 300.0, -500.0], 0.0)
        };
        let (first, second) = (hear([AT_160_KT; 2]), hear([fast; 2]));
        assert!(first.level < second.level && second.energy < first.energy);
        for both in [hear([AT_160_KT, fast]), hear([fast, AT_160_KT])] {
            assert!((both.level - first.level).abs() < 1e-4);
            assert!((both.energy / second.energy - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn a_vertical_segment_sounds_the_same_all_around() {
        let ends = [(0.0, 100.0), (0.0, 300.0)];
        let [east, north] =
            [[400.0, 0.0, 0.0], [0.0, 400.0, 0.0]].map(|at| heard(ends, 0.0, None, at));
        assert_eq!(east, north);
        let expected = level(400f32.hypot(100.0), Angle::rising(100.0, 400.0), 400.0);
        assert!((east.level - expected).abs() < 1e-4, "{east:?} {expected}");
    }

    #[test]
    fn a_segment_nearly_vertical_keeps_its_digits() {
        // 7 cm along the ground, 91 m up.
        let (flat, climb, height) = (0.07, 91.0, 2_400.0);
        let ends = [(0.0, height), (flat, height + climb)];
        let heard = heard(ends, 0.0, None, [1.5, 0.0, 0.0]);
        // Below it, the ground is felt from its first end, and the engines are seen square to its line.
        let over = height * flat / hypot(flat, climb);
        let (over, height) = (over as f32, height as f32);
        let expected = level(height, Angle::rising(over, 1.5), 1.5)
            + attenuation(Angle::rising(over, 1.5), 1.5)
            - attenuation(Angle::rising(height, 1.5), 1.5);
        assert!(
            (heard.level - expected).abs() < 1e-3,
            "{heard:?} {expected}"
        );
    }

    #[test]
    fn a_segment_without_length_has_a_level_and_no_energy() {
        let heard = heard([(0.0, 300.0); 2], 0.0, None, [400.0, 0.0, 0.0]);
        let expected = level(500.0, Angle::rising(300.0, 400.0), 400.0);
        assert!(
            (heard.level - expected).abs() < 1e-4,
            "{heard:?} {expected}"
        );
        assert_eq!((heard.energy, heard.distance), (0.0, 500.0));
    }

    #[test]
    fn a_place_higher_than_the_aircraft_hears_it_level() {
        let ends = [(-1_000.0, 500.0), (1_000.0, 500.0)];
        let above = heard(ends, 0.0, None, [300.0, 0.0, 600.0]).level;
        let away = 300f32.hypot(100.0);
        let expected = level(away, Angle::FLAT, 300.0);
        assert!((above - expected).abs() < 1e-4, "{above} {expected}");
        // On its very path, it is heard from 30 m.
        let there = heard(ends, 0.0, None, [0.0, 0.0, 500.0]).level;
        assert!((there - level(NEAREST_M, Angle::FLAT, 0.0)).abs() < 1e-4);
    }

    #[test]
    fn a_row_is_heard_as_each_of_its_places() {
        let grounds: [f32; 9] = std::array::from_fn(|i| 40.0 * (i % 4) as f32);
        let gains: [f32; 9] = std::array::from_fn(|i| 0.1 * i as f32);
        for run in [None, Some(Run::TakeOff), Some(Run::Landing)] {
            let source = source([(0.0, 1.0), (500.0, 60.0)], [AT_160_KT; 2], run);
            for north in [-300.0, 200.0, 900.0] {
                let row = Row {
                    first: 0,
                    east: -900.0,
                    north,
                    side: 250.0,
                    from: 1.0,
                    grounds: &grounds,
                    gains: &gains,
                };
                let (mut levels, mut energies, mut alone) = ([0.0; 9], [0.0; 9], [0.0; 9]);
                source.hear::<true>(&row, &mut levels, &mut energies);
                source.hear::<false>(&row, &mut alone, &mut []);
                assert_eq!(levels, alone);
                let (mut few, mut few_energies) = ([0.0; 9], [0.0; 9]);
                source.hear_all::<true>(&row, &mut few, &mut few_energies);
                assert_eq!((levels, energies), (few, few_energies));
                for i in 0..9 {
                    let heard = source.heard(row.place(i).map(f64::from), gains[i]);
                    assert_eq!(
                        (heard.level, heard.energy),
                        (levels[i], f64::from(energies[i]))
                    );
                }
            }
        }
    }

    #[test]
    fn an_endless_line_overhead_gives_the_tables() {
        // Right below, the engines under the wing take nothing away.
        let heard = heard([(-1e6, 609.6), (1e6, 609.6)], 0.0, None, [0.0; 3]);
        assert!((heard.level - 79.0).abs() < 0.01, "{heard:?}");
        assert!(
            (10.0 * libm::log10(heard.energy) - 88.0).abs() < 0.01,
            "{heard:?}"
        );
    }

    #[test]
    fn the_pieces_of_a_line_add_up() {
        let place = [800.0, 300.0, 0.0];
        let whole = heard([(-5_000.0, 500.0), (5_000.0, 500.0)], 0.0, None, place);
        let pieces = [-5_000.0, -1_000.0, 0.0, 900.0, 5_000.0];
        let sum: f64 = pieces
            .windows(2)
            .map(|ends| heard([(ends[0], 500.0), (ends[1], 500.0)], 0.0, None, place).energy)
            .sum();
        assert!((sum / whole.energy - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_loudest_moment_is_when_it_passes_the_nearest() {
        let heard = heard(
            [(1_600.0, 500.0), (9_600.0, 500.0)],
            0.0,
            None,
            [1_200.0, 3_600.0, 0.0],
        );
        let expected = 3_600.0 / f64::from(REFERENCE_SPEED) * 1000.0;
        assert!((heard.ms as f64 - expected).abs() < 2.0, "{heard:?}");
        assert!((heard.distance - 1_300.0).abs() < 0.01, "{heard:?}");
    }

    #[test]
    fn a_turn_is_louder_on_its_outer_side() {
        let ends = [(-5_000.0, 500.0), (5_000.0, 500.0)];
        let right = 25f64.to_radians();
        let [west, east] = [-800.0, 800.0].map(|x| heard(ends, right, None, [x, 0.0, 0.0]).level);
        let straight = heard(ends, 0.0, None, [800.0, 0.0, 0.0]).level;
        assert!(
            west > straight && straight > east,
            "{west} {straight} {east}"
        );
    }

    #[test]
    fn from_a_climb_to_a_descent_the_energy_is_that_of_the_quieter_end() {
        let emission = |phase, louder: f64, speed| {
            let [lamax, sel] =
                [LEVEL.lamax, LEVEL.sel].map(|curve| curve.map(|level| level + louder));
            Emission {
                level: Level {
                    phase,
                    lamax,
                    sel,
                    ..LEVEL
                },
                speed,
            }
        };
        let energy = |emissions| {
            source([(-500.0, 500.0), (500.0, 500.0)], emissions, None)
                .heard([300.0, 500.0, -500.0], 0.0)
                .energy
        };
        // Twice as fast is 3 dB less: with 2 dB more, the second end is still the quieter one, not with 5.
        let first = emission(Phase::Departure, 0.0, 80.0);
        for (louder, is_second) in [(2.0, true), (5.0, false)] {
            let second = emission(Phase::Approach, louder, 160.0);
            let quieter = if is_second { second } else { first };
            let ratio = energy([first, second]) / energy([quieter; 2]);
            assert!((ratio - 1.0).abs() < 1e-6, "{louder}: {ratio}");
        }
    }

    #[test]
    fn a_take_off_is_directed_behind_its_start() {
        let ends = [(0.0, 1.0), (500.0, 1.0)];
        let level = |north: f64, run| heard(ends, 0.0, run, [600.0, north, 0.0]).level;
        assert_eq!(level(250.0, Some(Run::TakeOff)), level(250.0, None));
        // The loudest is at some 130° from the nose, behind and to the side.
        assert!(level(-500.0, Some(Run::TakeOff)) > level(-3_000.0, Some(Run::TakeOff)) + 5.0);
        assert_ne!(level(-500.0, Some(Run::TakeOff)), level(-500.0, None));
    }

    #[test]
    fn no_place_hears_a_level_beyond_its_reach() {
        for azimuth in (90..=180).map(f64::from) {
            for is_jet in [true, false] {
                assert!(start_of_roll(is_jet, azimuth) < most_behind(is_jet));
            }
        }
        for run in [None, Some(Run::TakeOff), Some(Run::Landing)] {
            let source = source([(0.0, 1.0), (500.0, 60.0)], [AT_160_KT; 2], run);
            for level in [30.0, 50.0, 70.0, 95.0] {
                let reach = source.reach(level, 0.5);
                let mut nearest_under = f64::INFINITY;
                for i in 0..20_000 {
                    let (sine, cosine) = libm::sincos(f64::from(i));
                    let away = 20.0 * libm::exp10(f64::from(i % 1_000) / 250.0);
                    let heard = source.heard([away * sine, away * cosine, -1.0], 0.5);
                    assert!(f64::from(heard.level) < level || heard.distance <= reach);
                    if f64::from(heard.level) < level {
                        nearest_under = nearest_under.min(heard.distance);
                    }
                }
                // It is not far beyond what is heard.
                assert!(
                    reach < 10.0 * nearest_under.max(NEAREST_M.into()),
                    "{reach}"
                );
            }
        }
    }

    #[test]
    fn the_reach_is_where_the_loudest_place_hears_the_level() {
        let reach =
            |level, run| source([(0.0, 1.0), (500.0, 60.0)], [AT_160_KT; 2], run).reach(level, 0.0);
        // Beyond the last distance of the table, by its last slope: hardly further, never nearer.
        let [before, last] = [DISTANCES[8], DISTANCES[9]];
        let slope = (LEVEL.lamax[9] - LEVEL.lamax[8]) / libm::log10(last / before);
        let under = 30.0 - Installation::of(Mounting::Wing).most() - LEVEL.lamax[9];
        let exact = last * libm::exp10(under / slope);
        let beyond = reach(30.0, None) / exact - 1.0;
        assert!((0.0..1e-4).contains(&beyond), "{beyond}");
        // Between two of its distances, the further one.
        assert!((reach(70.0, None) / DISTANCES[6] - 1.0).abs() < 1e-6);
        // The air brings the level as much further as it adds.
        let source = source([(0.0, 1.0), (500.0, 60.0)], [AT_160_KT; 2], None);
        let further = source.reach(30.0, 2.0) / reach(28.0, None);
        assert!((further - 1.0).abs() < 1e-6, "{further}");
        // What a take-off adds behind it counts, for it alone.
        assert_eq!(reach(30.0, Some(Run::Landing)), reach(30.0, None));
        let louder = reach(30.0, Some(Run::TakeOff)) / reach(30.0 - most_behind(true), None);
        assert!((louder - 1.0).abs() < 1e-6, "{louder}");
    }

    #[test]
    fn the_a_weighting_is_that_of_its_formula() {
        for (n, (nominal, weighting)) in BANDS.into_iter().zip(A_WEIGHTING).enumerate() {
            // The exact middle of the band, then IEC 61672-1, annex E.
            let f = 1000.0 * libm::exp10((n as f64 - 13.0) / 10.0);
            assert!((nominal / f - 1.0).abs() < 0.02, "{nominal}");
            let square = |of: f64| f * f + of * of;
            let response = 12194.0 * 12194.0 * f * f * f * f
                / (square(20.6) * (square(107.7) * square(737.9)).sqrt() * square(12194.0));
            let expected = 20.0 * libm::log10(response) + 2.0;
            assert!((weighting - expected).abs() < 0.06, "{nominal}: {expected}");
        }
    }

    #[test]
    fn the_air_of_the_tables_adds_nothing() {
        let spectrum = anp::aircraft()["A320-211"]
            .spectrum(Phase::Departure)
            .to_owned();
        let same = added(&spectrum, &TABLE_AIR.map(|per_100_m| per_100_m / 100.0));
        assert!(same.iter().all(|change| change.abs() < 1e-9));
        // ISO 9613-1, table 1: at 10 °C and 70 %, 3.66 dB/km at 1 kHz and 32.8 at 4 kHz.
        let air = absorption(&Weather {
            celsius: 10.0,
            humidity: 70.0,
            pressure: 1013.25,
            wind: crate::air::Wind {
                speed: 0.0,
                from: None,
            },
            elevation: 0.0,
        });
        assert!(
            (air[13] * 1000.0 - 3.66).abs() < 0.05 && (air[19] * 1000.0 - 32.8).abs() < 0.5,
            "{air:?}"
        );
    }

    #[test]
    fn half_the_pressure_absorbs_half_at_half_the_frequency() {
        // The law of gases, with as much vapour in the air: half the pressure needs half the relative humidity.
        let air = |share: f64| {
            absorption(&Weather {
                celsius: 10.0,
                humidity: 70.0 * share,
                pressure: 1013.25 * share,
                wind: crate::air::Wind {
                    speed: 0.0,
                    from: None,
                },
                elevation: 0.0,
            })
        };
        let (whole, half) = (air(1.0), air(0.5));
        for n in [6, 9, 10, 13, 16, 19] {
            assert_eq!(BANDS[n - 3] * 2.0, BANDS[n]);
            let ratio = half[n - 3] / whole[n];
            assert!((ratio - 0.5).abs() < 1e-9, "{}: {ratio}", BANDS[n]);
        }
    }

    #[test]
    fn an_air_that_absorbs_nothing_gives_back_what_that_of_the_tables_takes() {
        // As loud to the ear at 1 and 4 kHz, where the spectra are given.
        let mut spectrum = [-300.0; 24];
        (spectrum[13], spectrum[19]) = (70.0, 69.0);
        let back = added(&spectrum, &[0.0; 24]);
        let given = DISTANCES
            .iter()
            .position(|distance| (distance - 304.8).abs() < 0.1)
            .unwrap();
        // 0.59 and 3.115 dB per 100 m.
        let [low, high] = [0.59, 3.115].map(|taken| libm::exp10(taken * 3.048 / 10.0));
        let expected = 10.0 * libm::log10((low + high) / 2.0);
        assert!(
            (back[given] - expected).abs() < 1e-3,
            "{back:?}, {expected}"
        );
    }

    #[test]
    fn a_dry_and_cold_air_absorbs_by_its_viscosity_alone() {
        let air = absorption(&Weather {
            celsius: -20.0,
            humidity: 0.0,
            pressure: 1013.25,
            wind: crate::air::Wind {
                speed: 0.0,
                from: None,
            },
            elevation: 0.0,
        });
        // The first term of ISO 9613-1, eq. 5, at 10 kHz; oxygen and nitrogen add little.
        let viscous = 8.686 * 1e8 * 1.84e-11 * (253.15f64 / 293.15).sqrt();
        assert!((1.0..1.06).contains(&(air[23] / viscous)), "{air:?}");
    }

    /// The rows of a table of the reference cases, by the names of their columns.
    macro_rules! cases {
        ($name:literal) => {{
            let text = include_str!(concat!("../reference/doc29-vol3/", $name, ".tsv"));
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(b'\t')
                .from_reader(text.as_bytes());
            let rows = reader.deserialize().collect::<Result<Vec<Case>, _>>();
            rows.unwrap()
        }};
    }
    type Case = std::collections::BTreeMap<String, String>;

    fn number(row: &Case, column: &str) -> f64 {
        row[column].parse().unwrap()
    }

    #[test]
    fn the_reference_cases_of_doc_29_are_found() {
        let npd = cases!("npd");
        let curve = |case: &str, metric: &str, power: f64| {
            let rows = npd.iter().filter(|row| {
                row["aircraft"] == case[..4] && row["mode"] == case[4..5] && row["metric"] == metric
            });
            let mut rows: Vec<_> = rows
                .map(|row| {
                    let level = |i: usize| number(row, &format!("l{}", i + 1));
                    (number(row, "power"), std::array::from_fn(level))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            anp::read(&rows, power)
        };
        let aircraft: std::collections::BTreeMap<String, Aircraft> = cases!("aircraft")
            .iter()
            .map(|row| {
                let mut aircraft = anp::aircraft()["A320-211"].clone();
                aircraft.is_jet = row["engine_type"] == "Jet";
                aircraft.mounting = match &row["lateral_directivity"][..] {
                    "Wing" => Mounting::Wing,
                    "Fuselage" => Mounting::Fuselage,
                    _ => Mounting::Propeller,
                };
                (row["aircraft"].clone(), aircraft)
            })
            .collect();
        let end = |row: &Case, i: usize| {
            let case = &row["case"];
            let value = |name: &str| number(row, &name.replace('#', &i.to_string()));
            let place = Place {
                at: Point {
                    east: value("x#_m"),
                    north: value("y#_m"),
                },
                altitude: value("z#_m"),
                height: None,
                ms: 0,
            };
            let level = Level {
                phase: if &case[4..5] == "A" {
                    Phase::Approach
                } else {
                    Phase::Departure
                },
                thrust: value("p#"),
                // Doc 29 counts it to the left.
                bank: -number(row, "bank_deg").to_radians(),
                lamax: curve(case, "LAmax", value("p#")),
                sel: curve(case, "SEL", value("p#")),
            };
            (
                place,
                Emission {
                    level,
                    speed: value("v#_mps"),
                },
            )
        };
        let segments: Vec<(String, Segment)> = cases!("segments")
            .iter()
            .map(|row| {
                let run = match &row["roll"][..] {
                    "take_off" => Some(Run::TakeOff),
                    "landing" => Some(Run::Landing),
                    _ => None,
                };
                let segment = Segment::between(end(row, 1), end(row, 2), run, None);
                (row["case"].clone(), segment)
            })
            .collect();
        let receptors = cases!("receptors");
        let gain = crate::air::Air::standard(0.0).impedance_gain();
        let wanted = cases!("sel");
        assert_eq!(wanted.len(), 99);
        for row in &wanted {
            let (case, receptor) = (&row["case"], &row["receptor"]);
            let at = receptors
                .iter()
                .find(|row| row["receptor"] == *receptor)
                .unwrap();
            let energy = |segment: &Segment| {
                let first = segment.places[0];
                let place = [
                    number(at, "x_m") - first.at.east,
                    number(at, "y_m") - first.at.north,
                    number(at, "z_m") - first.altitude,
                ];
                Source::new(segment, &aircraft[&case[..4]], [&[0.0; 10]; 2])
                    .heard(place, gain as f32)
                    .energy
            };
            let sum: f64 = segments
                .iter()
                .filter(|(of, _)| of == case)
                .map(|(_, segment)| energy(segment))
                .sum();
            let difference = 10.0 * libm::log10(sum) - number(row, "sel_db");
            // They are given to a hundredth.
            assert!(
                difference.abs() < 0.02,
                "{case} {receptor}: {difference:.4} dB"
            );
        }
    }
}
