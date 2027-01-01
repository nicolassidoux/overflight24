//! The aircraft of the noise and performance tables of Directive (EU) 2015/996 (`reference/cnossos-eu-anp`), in SI units.

use std::collections::{BTreeMap, BTreeSet};

use crate::air::Air;

const POUND: f64 = 0.45359237;
const POUND_FORCE: f64 = 4.4482216152605;
const FOOT: f64 = 0.3048;
const KNOT: f64 = 1852.0 / 3600.0;
const HORSEPOWER: f64 = 745.6998715822702;

/// Between the take-off thrust in °C and that of a hotter air (D29 eq. B-11).
const BREAK_CELSIUS: f64 = 30.0;
/// A thrust beyond the table changes a level by no more, in dB.
const MOST_BEYOND_DB: f64 = 5.0;

/// A level at each of the ten distances of the tables, in dB(A).
pub type Curve = [f64; 10];
/// A level in each of the 24 third octaves from 50 Hz to 10 kHz, at 304.8 m.
pub type Spectrum = [f64; 24];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Departure,
    Approach,
}

/// Where the engines are, which shapes the sound to the sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mounting {
    Wing,
    Fuselage,
    Propeller,
}

#[derive(Clone, Debug)]
pub struct Aircraft {
    pub engines: f64,
    pub is_jet: bool,
    pub mounting: Mounting,
    /// The largest static thrust of an engine, in N.
    pub static_thrust: f64,
    pub max_landing: f64,
    /// Its noise table is read by the speed of rotation, which is not known.
    by_rotation: bool,
    flaps: Vec<Flap>,
    pub take_off_thrust: Option<Rating>,
    pub idle: Option<Rating>,
    /// By the length of the trip.
    stages: Vec<Stage>,
    /// The speeds of the steps of the default approach, with their flaps.
    approach: Vec<(f64, Option<usize>)>,
    pub landing_roll: Option<LandingRoll>,
    /// For a departure and for an approach.
    noise: [Noise; 2],
    spectra: [Spectrum; 2],
}

#[derive(Clone, Debug)]
pub struct Flap {
    phase: Phase,
    name: String,
    /// The drag over the lift.
    pub drag: f64,
    /// For the length of a take-off roll, in m·N/kg², and the speed at its end, in m/s/√kg (D29 eq. B-15, B-16).
    pub b: Option<f64>,
    pub c: Option<f64>,
}

/// A departure of a length of trip.
#[derive(Clone, Debug)]
pub struct Stage {
    number: u8,
    /// In kg.
    pub mass: f64,
    accelerations: Vec<(f64, Option<usize>)>,
    last: Option<usize>,
    take_off: Option<usize>,
}

/// The roll after a landing: the reverse thrust, then the taxi, in shares of the static thrust.
#[derive(Clone, Copy, Debug)]
pub struct LandingRoll {
    pub touchdown: f64,
    pub distance: f64,
    pub reverse: f64,
    pub taxi: f64,
    /// The calibrated speeds at the start of the deceleration and of the taxi, in m/s.
    pub speed: f64,
    pub taxi_speed: f64,
}

/// The thrust of an engine at a rating, corrected by the pressure, in N.
#[derive(Clone, Copy, Debug)]
pub enum Rating {
    Jet {
        warm: Jet,
        hot: Hot,
    },
    /// The power it gives to the air, in W.
    Propeller(f64),
}

/// The coefficients of D29 eq. B-1.
#[derive(Clone, Copy, Debug)]
pub struct Jet {
    e: f64,
    f: f64,
    ga: f64,
    gb: f64,
    h: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum Hot {
    /// Eq. B-10.
    Coefficients(Jet),
    /// Eq. B-11.
    Break,
    Same,
}

/// The state a thrust depends on; speeds in m/s, altitude in m.
#[derive(Clone, Copy, Debug)]
pub struct Condition {
    pub air: Air,
    pub altitude: f64,
    pub airspeed: f64,
}

impl Condition {
    pub fn calibrated(&self) -> f64 {
        libm::sqrt(self.air.sigma()) * self.airspeed
    }
}

/// The levels at each thrust, by increasing thrust.
#[derive(Clone, Debug)]
struct Noise {
    lamax: Vec<(f64, Curve)>,
    sel: Vec<(f64, Curve)>,
}

impl Jet {
    fn thrust(self, at: &Condition) -> f64 {
        let altitude = self.ga * at.altitude + self.gb * at.altitude * at.altitude;
        self.e + self.f * at.calibrated() + altitude + self.h * at.air.celsius()
    }
}

impl Rating {
    pub fn thrust(self, at: &Condition) -> f64 {
        let (warm, hot) = match self {
            Self::Propeller(power) => return power / at.airspeed / at.air.delta,
            Self::Jet { warm, hot } => (warm, hot),
        };
        let cooler = |celsius: f64| 1.0 - 0.006 * celsius;
        let hot = match hot {
            Hot::Coefficients(hot) => hot.thrust(at),
            Hot::Break => {
                let at_break = (warm.e + warm.h * BREAK_CELSIUS) / cooler(BREAK_CELSIUS);
                warm.f * at.calibrated() + at_break * cooler(at.air.celsius())
            }
            Hot::Same => return warm.thrust(at),
        };
        warm.thrust(at).min(hot)
    }
}

/// The levels at a thrust: linear between two rows and beyond them.
pub fn read(rows: &[(f64, Curve)], thrust: f64) -> Curve {
    let upper = rows
        .partition_point(|(power, _)| *power < thrust)
        .clamp(1, rows.len() - 1);
    let ((low, a), (high, b)) = (rows[upper - 1], rows[upper]);
    let share = (thrust - low) / (high - low);
    let edge = share.clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        let level = |share: f64| a[i] + (b[i] - a[i]) * share;
        level(share).clamp(level(edge) - MOST_BEYOND_DB, level(edge) + MOST_BEYOND_DB)
    })
}

impl Aircraft {
    /// Whether the tables give all it takes to find its thrust and its levels.
    pub fn is_usable(&self) -> bool {
        !self.by_rotation
            && !self.flaps.is_empty()
            && !self.stages.is_empty()
            && self.take_off_thrust.is_some()
    }

    pub fn mass(&self, phase: Phase, stage: &Stage) -> f64 {
        /// The share of the largest landing mass an aircraft lands with.
        const LANDING: f64 = 0.9;
        match phase {
            Phase::Departure => stage.mass,
            Phase::Approach => LANDING * self.max_landing,
        }
    }

    /// The departure of the first length of trip at or above the one wanted, else the longest.
    pub fn stage(&self, wanted: u8) -> &Stage {
        self.stages
            .iter()
            .find(|stage| stage.number >= wanted)
            .unwrap_or(&self.stages[self.stages.len() - 1])
    }

    /// The flaps of the default procedure at a calibrated speed; where it names none, the cleanest.
    pub fn flap(&self, phase: Phase, stage: &Stage, speed: f64) -> &Flap {
        let named = match phase {
            Phase::Departure => stage
                .accelerations
                .iter()
                .find(|(end, _)| *end >= speed)
                .map_or(stage.last, |(_, flap)| *flap),
            Phase::Approach => {
                let step = self
                    .approach
                    .iter()
                    .rfind(|(start, _)| *start >= speed)
                    .or(self.approach.first());
                step.and_then(|(_, flap)| *flap)
            }
        };
        let cleanest = || {
            self.flaps
                .iter()
                .min_by(|a, b| a.drag.total_cmp(&b.drag))
                .unwrap()
        };
        named.map_or_else(cleanest, |flap| &self.flaps[flap])
    }

    pub fn take_off_flap(&self, stage: &Stage) -> Option<&Flap> {
        stage.take_off.map(|flap| &self.flaps[flap])
    }

    /// The LAmax and the SEL at a thrust.
    pub fn levels(&self, phase: Phase, thrust: f64) -> (Curve, Curve) {
        let noise = &self.noise[phase as usize];
        (read(&noise.lamax, thrust), read(&noise.sel, thrust))
    }

    /// The LAmax at 1 000 ft at the highest thrust of a departure and at the lowest of an approach, to compare aircraft.
    pub fn loudness(&self) -> [f64; 2] {
        const AT_1000_FT: usize = 3;
        let [departure, approach] = &self.noise;
        [
            departure.lamax[departure.lamax.len() - 1].1[AT_1000_FT],
            approach.lamax[0].1[AT_1000_FT],
        ]
    }

    pub fn spectrum(&self, phase: Phase) -> &Spectrum {
        &self.spectra[phase as usize]
    }
}

// Reading the tables

macro_rules! table {
    ($name:literal) => {
        Table::read(include_str!(concat!(
            "../reference/cnossos-eu-anp/",
            $name,
            ".csv"
        )))
    };
}

/// A table, which is in the program: a value out of its form is a fault of the program, and stops it.
pub struct Table(pub Vec<csv::StringRecord>);

impl Table {
    pub fn read(text: &str) -> Self {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(text.as_bytes());
        Self(
            reader
                .records()
                .collect::<Result<_, _>>()
                .expect("a table of the program"),
        )
    }

    fn of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a csv::StringRecord> {
        self.0.iter().filter(move |row| &row[0] == id)
    }
}

/// A number of a table, none for an empty cell.
fn number(cell: &str) -> Option<f64> {
    (!cell.is_empty()).then(|| {
        cell.parse()
            .unwrap_or_else(|_| panic!("{cell} in a table of the program"))
    })
}

pub fn needed(cell: &str) -> f64 {
    number(cell).expect("a number in a table of the program")
}

fn phase(word: &str) -> Phase {
    match word {
        "D" | "Departure" => Phase::Departure,
        "A" | "Approach" => Phase::Approach,
        _ => panic!("{word} in a table of the program"),
    }
}

/// The aircraft of the tables by their names.
pub fn aircraft() -> BTreeMap<String, Aircraft> {
    let types = table!("I-2_aircraft");
    let (coefficients, weights) = (
        table!("I-1_aerodynamic_coefficients"),
        table!("I-6_weights"),
    );
    let (approaches, departures) = (table!("I-3_approach_steps"), table!("I-4_departure_steps"));
    let (jets, propellers) = (
        table!("I-7_jet_coefficients"),
        table!("I-8_propeller_coefficients"),
    );
    let noise = table!("I-9_npd");
    let spectra = Spectra::read(&types);
    let aircraft = types.0.iter().map(|row| {
        let id = &row[0];
        let static_thrust = needed(&row[9]) * POUND_FORCE;
        let flap = |row: &csv::StringRecord| Flap {
            phase: phase(&row[1]),
            name: row[2].to_owned(),
            drag: needed(&row[6]),
            b: number(&row[3]).map(|b| b * FOOT * POUND_FORCE / (POUND * POUND)),
            c: number(&row[4]).map(|c| c * KNOT / POUND.sqrt()),
        };
        let flaps: Vec<Flap> = coefficients.of(id).map(flap).collect();
        // Some steps name flaps that the coefficients give for the other phase only.
        let named = |phase: Phase, name: &str| {
            let of = |own: bool| {
                flaps
                    .iter()
                    .position(|f| f.name == name && (f.phase == phase) == own)
            };
            of(true).or_else(|| of(false))
        };
        let max_take_off = needed(&row[6]) * POUND;
        let stage = |row: &csv::StringRecord| -> Option<Stage> {
            // The table also holds a weight for the longest range, M.
            let number: u8 = row[1].parse().ok()?;
            let steps = || {
                departures
                    .of(id)
                    .filter(|step| &step[1] == "DEFAULT" && step[2] == row[1])
            };
            let flap = |step: &csv::StringRecord| named(Phase::Departure, &step[6]);
            let accelerations = steps().filter(|step| step[4].starts_with("Accelerate"));
            let mass = needed(&row[2]) * POUND;
            Some(Stage {
                number,
                // The table gives some a mass over the largest of the aircraft.
                mass: mass.min(max_take_off),
                accelerations: accelerations
                    .filter_map(|s| Some((number_of_speed(&s[9])?, flap(s))))
                    .collect(),
                last: steps().last().and_then(flap),
                take_off: steps().find(|step| &step[4] == "Takeoff").and_then(flap),
            })
        };
        let approach = approaches
            .of(id)
            .filter(|s| &s[1] == "DEFAULT" && !matches!(&s[3], "Land" | "Decelerate"));
        let approach =
            approach.filter_map(|s| Some((number_of_speed(&s[6])?, named(Phase::Approach, &s[4]))));
        let jet = |rating: &str| {
            let row = jets.of(id).find(|row| &row[1] == rating)?;
            let value = |i: usize, unit: f64| needed(&row[i]) * unit;
            Some(Jet {
                e: value(2, POUND_FORCE),
                f: value(3, POUND_FORCE / KNOT),
                ga: value(4, POUND_FORCE / FOOT),
                gb: value(5, POUND_FORCE / (FOOT * FOOT)),
                h: value(6, POUND_FORCE),
            })
        };
        let rating = |warm: &str, hot: &str, otherwise: Hot| {
            Some(Rating::Jet {
                warm: jet(warm)?,
                hot: jet(hot).map_or(otherwise, Hot::Coefficients),
            })
        };
        let propeller = || {
            let row = propellers.of(id).find(|row| &row[1] == "MaxTakeoff")?;
            Some(Rating::Propeller(
                needed(&row[2]) * needed(&row[3]) * HORSEPOWER,
            ))
        };
        let unit = match &row[12] {
            "CNT (lb)" => POUND_FORCE,
            "CNT (% of Max Static Thrust)" => static_thrust / 100.0,
            "Other (RPM)" => 1.0,
            other => panic!("{other} in a table of the program"),
        };
        let curves = |mode: Phase, metric: &str| {
            let rows = noise
                .of(&row[11])
                .filter(|row| &row[1] == metric && phase(&row[2]) == mode);
            let level = |row: &csv::StringRecord| std::array::from_fn(|i| needed(&row[4 + i]));
            let mut rows: Vec<(f64, Curve)> = rows
                .map(|row| (needed(&row[3]) * unit, level(row)))
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(
                rows.len() >= 2,
                "two rows at least in a noise table of the program"
            );
            rows
        };
        let phases = [Phase::Departure, Phase::Approach];
        let aircraft = Aircraft {
            engines: needed(&row[3]),
            is_jet: &row[2] == "Jet",
            mounting: match &row[15] {
                "Wing" => Mounting::Wing,
                "Fuselage" => Mounting::Fuselage,
                "Prop" => Mounting::Propeller,
                other => panic!("{other} in a table of the program"),
            },
            static_thrust,
            max_landing: needed(&row[7]) * POUND,
            by_rotation: &row[12] == "Other (RPM)",
            take_off_thrust: rating("MaxTakeoff", "MaxTkoffHiTemp", Hot::Break).or_else(propeller),
            idle: rating("IdleApproach", "IdleApproachHiTemp", Hot::Same),
            stages: weights.of(id).filter_map(stage).collect(),
            approach: approach.collect(),
            landing_roll: landing_roll(&approaches, id),
            noise: phases.map(|phase| Noise {
                lamax: curves(phase, "LAmax"),
                sel: curves(phase, "SEL"),
            }),
            spectra: [spectra.of(&row[14], row), spectra.of(&row[13], row)],
            flaps,
        };
        (id.to_owned(), aircraft)
    });
    aircraft.collect()
}

fn number_of_speed(cell: &str) -> Option<f64> {
    number(cell).map(|knots| knots * KNOT)
}

/// The last steps of the first approach: a landing, a deceleration, and the taxi.
fn landing_roll(approaches: &Table, id: &str) -> Option<LandingRoll> {
    let first = approaches.of(id).map(|step| &step[1]).min()?;
    let steps: Vec<_> = approaches.of(id).filter(|step| &step[1] == first).collect();
    let [.., land, slow, taxi] = steps[..] else {
        return None;
    };
    if (&land[3], &slow[3], &taxi[3], number(&taxi[9]))
        != ("Land", "Decelerate", "Decelerate", Some(0.0))
    {
        return None;
    }
    Some(LandingRoll {
        touchdown: number(&land[8])? * FOOT,
        distance: number(&slow[9])? * FOOT,
        reverse: number(&slow[10])? / 100.0,
        taxi: number(&taxi[10])? / 100.0,
        speed: number_of_speed(&slow[6])?,
        taxi_speed: number_of_speed(&taxi[6])?,
    })
}

/// The bands every class gives, 50 to 500 Hz, and those that say how much louder a class is than another.
const LOWER: usize = 11;
const COMPARED: std::ops::Range<usize> = 8..11;

struct Class {
    id: String,
    phase: Phase,
    levels: Vec<f64>,
    /// The kinds of the aircraft that name it.
    kinds: BTreeSet<(bool, String)>,
}

struct Spectra(Vec<Class>);

/// Whether it is a jet, and its number of engines.
fn kind(aircraft: &csv::StringRecord) -> (bool, String) {
    (&aircraft[2] == "Jet", aircraft[3].to_owned())
}

impl Spectra {
    fn read(types: &Table) -> Self {
        let class = |row: &csv::StringRecord| {
            let named = types
                .0
                .iter()
                .filter(|a| a[13] == row[0] || a[14] == row[0]);
            let levels: Vec<f64> = row.iter().skip(3).map_while(number).collect();
            assert!(
                levels.len() == 24 || levels.len() == LOWER,
                "a spectrum of the program"
            );
            Class {
                id: row[0].to_owned(),
                phase: phase(&row[1]),
                levels,
                kinds: named.map(kind).collect(),
            }
        };
        let mut classes: Vec<Class> = table!("I-10_spectral_classes")
            .0
            .iter()
            .map(class)
            .collect();
        classes.sort_by_key(|class| class.id.parse::<u32>().expect("a class of the program"));
        Self(classes)
    }

    /// The spectrum of a class. One without its upper bands takes those of the nearest whole one of the same phase, kind
    /// of engine and number of engines, shifted to its level.
    fn of(&self, id: &str, aircraft: &csv::StringRecord) -> Spectrum {
        let own = self
            .0
            .iter()
            .find(|class| class.id == id)
            .expect("a class of the program");
        if let Ok(whole) = Spectrum::try_from(&own.levels[..]) {
            return whole;
        }
        let same = |class: &&Class| {
            class.levels.len() == 24
                && class.phase == own.phase
                && class.kinds.contains(&kind(aircraft))
        };
        let shift = |class: &Class| {
            COMPARED
                .map(|n| own.levels[n] - class.levels[n])
                .sum::<f64>()
                / COMPARED.len() as f64
        };
        let distance = |class: &Class| -> f64 {
            let shift = shift(class);
            (0..LOWER)
                .map(|n| own.levels[n] - class.levels[n] - shift)
                .map(|d| d * d)
                .sum()
        };
        let near = self
            .0
            .iter()
            .filter(same)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let near = near.expect("a like class in the program");
        std::array::from_fn(|n| {
            if n < LOWER {
                own.levels[n]
            } else {
                near.levels[n] + shift(near)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_read_whole() {
        let aircraft = aircraft();
        assert_eq!(aircraft.len(), 153);
        // Without flaps in the tables, or with a noise read by the speed of rotation.
        let unusable = aircraft.iter().filter(|(_, a)| !a.is_usable());
        let unusable: Vec<&str> = unusable.map(|(name, _)| &name[..]).collect();
        let old = "707 707120 720 727200 747100 CNA206 CNA20T DC820 PA28 PA31 SABR80";
        assert_eq!(unusable.join(" "), old);
        let a320 = &aircraft["A320-211"];
        assert_eq!(
            (a320.engines, a320.is_jet, a320.mounting),
            (2.0, true, Mounting::Wing)
        );
        assert!(
            a320.landing_roll.is_some() && a320.stage(1).number == 1 && a320.stage(11).number < 11
        );
        // The table gives 169 800 lb for its longest trips, over its largest mass.
        assert_eq!(a320.stage(5).mass, 169_756.0 * POUND);
        // The upper bands of the A350 come from another class.
        assert!(
            aircraft["A350-941"].spectra[0]
                .iter()
                .all(|level| *level > 20.0)
        );
    }

    #[test]
    fn a_level_is_linear_in_the_thrust_and_bounded_beyond() {
        let rows = [(100.0, [80.0; 10]), (200.0, [90.0; 10])];
        for (thrust, level) in [
            (100.0, 80.0),
            (150.0, 85.0),
            (230.0, 93.0),
            (500.0, 95.0),
            (0.0, 75.0),
        ] {
            assert!((read(&rows, thrust)[0] - level).abs() < 1e-9, "{thrust}");
        }
    }

    #[test]
    fn a_hot_day_takes_thrust_away() {
        let warm = Jet {
            e: 100_000.0,
            f: -100.0,
            ga: 0.0,
            gb: 0.0,
            h: 0.0,
        };
        let rating = Rating::Jet {
            warm,
            hot: Hot::Break,
        };
        let at = |celsius: f64| {
            let air = Air {
                kelvin: celsius + 273.15,
                delta: 1.0,
            };
            rating.thrust(&Condition {
                air,
                altitude: 0.0,
                airspeed: 0.0,
            })
        };
        assert_eq!((at(10.0), at(30.0)), (100_000.0, 100_000.0));
        // (1 − 0.006 × 40) / (1 − 0.006 × 30).
        assert!((at(40.0) - 100_000.0 * 0.76 / 0.82).abs() < 1e-6);
    }

    fn near(found: f64, expected: f64) {
        assert!(
            (found - expected).abs() <= 1e-9 * expected.abs(),
            "{found} {expected}"
        );
    }

    #[test]
    fn the_values_of_the_tables_are_brought_to_si_units() {
        // Computed apart from the program, from the rows of the tables.
        let aircraft = aircraft();
        let a320 = &aircraft["A320-211"];
        let stage = a320.stage(1);
        near(a320.static_thrust, 111_205.540_381_512_49);
        near(a320.mass(Phase::Departure, stage), 60_509.222_158);
        near(
            a320.mass(Phase::Approach, stage),
            0.9 * 64_499.927_829_260_01,
        );
        let flap = a320.take_off_flap(stage).unwrap();
        near(flap.b.unwrap(), 0.050_747_776_799_949_254);
        near(flap.c.unwrap(), 0.301_630_426_750_356_84);
        let roll = a320.landing_roll.unwrap();
        near(roll.touchdown, 92.5068);
        near(roll.distance, 832.591_68);
        near(roll.reverse, 0.4);
        near(roll.taxi, 0.1);
        near(roll.speed, 66.672);
        near(roll.taxi_speed, 15.433_333_333_333_334);
    }

    #[test]
    fn a_thrust_follows_its_equation() {
        // Computed apart from the program, by D29 eq. B-1, at 5 °C, then at 35 °C where the hot coefficients give less.
        let aircraft = aircraft();
        let a320 = &aircraft["A320-211"];
        let at = |celsius: f64| Condition {
            air: Air {
                kelvin: celsius + 273.15,
                delta: 0.9,
            },
            altitude: 1_000.0,
            airspeed: 100.0,
        };
        let take_off = a320.take_off_thrust.unwrap();
        near(take_off.thrust(&at(5.0)), 90_122.167_433_505_22);
        near(take_off.thrust(&at(35.0)), 82_781.579_085_363_89);
        near(a320.idle.unwrap().thrust(&at(5.0)), 1_500.215_407_755_381_9);
        // 0.9 × 587 hp, over 100 m/s and 0.9 of the pressure.
        let dhc6 = aircraft["DHC6"].take_off_thrust.unwrap();
        near(dhc6.thrust(&at(5.0)), 4_377.258_246_187_927);
        // The speed and the temperature, beyond the break.
        let warm = Jet {
            e: 100_000.0,
            f: -100.0,
            ga: 0.0,
            gb: 0.0,
            h: -10.0,
        };
        let rating = Rating::Jet {
            warm,
            hot: Hot::Break,
        };
        let hot = Condition {
            air: Air {
                kelvin: 313.15,
                delta: 1.0,
            },
            altitude: 0.0,
            airspeed: 50.0,
        };
        near(rating.thrust(&hot), 87_608.613_735_258_93);
    }

    #[test]
    fn the_flaps_are_those_of_the_step_of_a_speed() {
        const KNOTS: f64 = KNOT;
        let aircraft = aircraft();
        let drag = |name: &str, phase: Phase, knots: f64| {
            let of = &aircraft[name];
            of.flap(phase, of.stage(1), knots * KNOTS).drag
        };
        for (knots, expected) in [
            (175.0, 0.071_403),
            // The other lengths of trip and the other procedures change their flaps elsewhere.
            (187.6, 0.066_827),
            (202.2, 0.066_827),
            (240.0, 0.056_281),
            (280.0, 0.056_281),
        ] {
            assert_eq!(drag("A320-211", Phase::Departure, knots), expected);
        }
        // Those of the second length of trip, which come later than those of the first.
        let a320 = &aircraft["A320-211"];
        let flap = a320.flap(Phase::Departure, a320.stage(2), 188.0 * KNOTS);
        assert_eq!(flap.drag, 0.071_403);
        // The full flaps on the last steps; before, the cleanest, for none is named.
        assert_eq!(drag("A320-211", Phase::Approach, 116.0), 0.115_86);
        assert_eq!(drag("A320-211", Phase::Approach, 155.0), 0.056_281);
        assert_eq!(drag("A320-211", Phase::Approach, 300.0), 0.056_281);
        // Its flaps `10` are given for a departure only.
        assert_eq!(drag("DHC830", Phase::Approach, 120.0), 0.076_309);
        assert_eq!(drag("DHC830", Phase::Approach, 100.0), 0.103_483);
    }

    #[test]
    fn a_take_off_rolls_with_the_flaps_of_its_own_step_and_phase() {
        let aircraft = aircraft();
        // The flaps `TO` of the first are given for an approach too, without what a roll needs; the second changes its
        // flaps just after the take-off.
        for (name, c) in [("F10062", 0.5162), ("747400", 0.213_38)] {
            let of = &aircraft[name];
            let flap = of.take_off_flap(of.stage(1)).unwrap();
            near(flap.c.unwrap(), c * KNOT / POUND.sqrt());
        }
    }

    #[test]
    fn the_levels_are_those_of_the_rows_of_a_thrust() {
        let aircraft = aircraft();
        let a320 = &aircraft["A320-211"];
        let first = |name: &str, phase: Phase, thrust: f64| {
            let (lamax, sel) = aircraft[name].levels(phase, thrust);
            [lamax[0], sel[0]].map(|level| (level * 1e6).round() / 1e6)
        };
        let pounds = |thrust: f64| thrust * POUND_FORCE;
        assert_eq!(
            first("A320-211", Phase::Departure, pounds(12_000.0)),
            [100.3, 100.9]
        );
        assert_eq!(
            first("A320-211", Phase::Approach, pounds(2_700.0)),
            [91.7, 96.6]
        );
        // In percent of the static thrust.
        assert_eq!(
            first("DHC830", Phase::Departure, pounds(4_918.0)),
            [85.2, 87.0]
        );
        assert_eq!(
            first("DHC830", Phase::Approach, pounds(0.4 * 4_918.0)),
            [90.0, 91.8]
        );
        assert_eq!(a320.loudness(), [88.9, 74.8]);
        assert_eq!(a320.spectrum(Phase::Departure)[0], 56.7);
        assert_eq!(a320.spectrum(Phase::Approach)[0], 68.5);
    }

    #[test]
    fn a_spectrum_without_its_upper_bands_takes_those_of_the_nearest() {
        // Computed apart from the program. By classes: 139 takes 105, 239 takes 216, 140 takes 110, 240 takes 216.
        let aircraft = aircraft();
        for (name, phase, own, upper, last) in [
            ("A350-941", Phase::Departure, 71.8, 71.2667, 37.5667),
            ("A350-941", Phase::Approach, 71.1, 71.8, 34.2),
            ("ATR72", Phase::Departure, 75.4, 69.8, 24.3),
            ("ATR72", Phase::Approach, 73.3, 73.3333, 35.7333),
        ] {
            let spectrum = aircraft[name].spectrum(phase);
            for (band, expected) in [(10, own), (11, upper), (23, last)] {
                assert!((spectrum[band] - expected).abs() < 1e-4, "{name} {band}");
            }
        }
    }
}
