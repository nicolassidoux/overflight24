//! From the inputs to the maps and their summary: the steps of `docs/METHOD.md`, in their order.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use anyhow::{Result, bail};
use rayon::prelude::*;

use crate::anp::Aircraft;
use crate::card::Card;
use crate::exposure::{Exposure, HourOf};
use crate::grid::Grid;
use crate::maps::{Map, Sets, energy_map};
use crate::movements::{self, Flows};
use crate::observations::Observations;
use crate::path;
use crate::points::{Listener, Told};
use crate::progress::Progress;
use crate::reception::{self, Reception};
use crate::source::{self, Source};
use crate::summary::Summary;
use crate::terrain::Terrain;
use crate::time::{Hour, Period};
use crate::tracks::{self, Flight, Lines};
use crate::types::{Origin, Proxy, Registry, Substitutions, Tables, Unknown};
use crate::weather;
use crate::zone::{Part, Zone};

/// What does not depend on the observations.
pub struct Fixed<'a> {
    pub grid: &'a Grid,
    pub terrain: &'a Terrain,
    pub period: Period,
    pub zone: &'a Zone,
    pub aircraft: &'a BTreeMap<String, Aircraft>,
    pub substitutions: &'a Substitutions,
    /// The noise tables to compute the maps with, each in full.
    pub tables: &'static [Tables],
    pub listeners: &'a [Listener],
    /// Whether the far sound is computed by blocks.
    pub is_fast: bool,
    /// The graphics card that computes the sound, if one can.
    pub card: Option<&'a Card>,
}

/// By what an aircraft is counted, or why it is not, in the words of the summary.
fn reason(proxy: &Result<Proxy, Unknown>, aircraft: &BTreeMap<String, Aircraft>) -> &'static str {
    match proxy {
        Err(Unknown::Type) => "Left out, type not known",
        Err(Unknown::Proxy(_)) => "Left out, no noise data for the type",
        Ok(proxy) if !aircraft[&proxy.name].is_usable() => {
            "Left out, noise data the method cannot use"
        }
        Ok(proxy) => match proxy.origin {
            Origin::Published => "Counted, by a published table",
            Origin::Project => "Counted, by the table of the project, corrected by 5 dB at most",
            Origin::ProjectFar => "Counted, by the table of the project, corrected by over 5 dB",
        },
    }
}

/// The hour and the track of a take-off or a landing.
type Direction = (Hour, f64);

/// The take-offs and the landings of a flight whose track is known, and its points in flight heard on the map.
fn movements_of(flight: &Flight, fixed: &Fixed, lines: &Lines) -> (Vec<Direction>, usize) {
    let states = flight.states(fixed.grid, fixed.terrain, lines);
    let (up, down) = movements::of(&states);
    let directions = [up, down].into_iter().flatten().filter_map(|movement| {
        let state = &states[movement.at];
        Some((Hour::of(state.ms), state.track?))
    });
    let in_flight = states
        .iter()
        .filter(|state| !state.on_ground && !source::is_too_high(state));
    (directions.collect(), in_flight.count())
}

/// What is computed: the maps by the noise tables asked for, in their order; the reception, by cell; and the passes at the
/// listeners, by the first of these tables.
pub struct Computed {
    pub maps: Vec<Vec<Map>>,
    pub reception: Vec<Reception>,
    pub told: Vec<Told>,
}

pub fn maps(
    fixed: &Fixed,
    seen: Observations,
    registry: &Registry,
    weather: weather::Hours,
    summary: &mut Summary,
) -> Result<Computed> {
    let progress = Progress::begin("Cleaning the tracks, finding the flights and the flows");
    let (mut flights, lines, falsified) = tracks::clean(seen.near, fixed.grid, fixed.terrain);
    // In the order of time, by which the sound is computed.
    flights.sort_by_key(|flight| (flight.points[0].ms, flight.address));
    let of_flights: Vec<_> = flights
        .par_iter()
        .map(|flight| movements_of(flight, fixed, &lines))
        .collect();
    let directions: Vec<Direction> = of_flights.iter().flat_map(|(d, _)| d).copied().collect();
    let flows = Flows::of(&directions);
    println!(
        "  {} flights, {} take-offs and landings, flows {:?}",
        flights.len(),
        directions.len(),
        flows.directions
    );
    progress.end();
    let progress = Progress::begin("Telling the reception");
    let reception = reception::of(&flights, fixed.grid, fixed.terrain, &lines, fixed.period);
    progress.end();

    let hours = |of: &dyn Fn(Hour) -> bool| -> Vec<Hour> {
        let all = (fixed.period.first.0..=fixed.period.last.0).map(Hour);
        all.filter(|hour| of(*hour)).collect()
    };
    let missing = hours(&|hour| !seen.hours.contains(&hour));
    let without_weather =
        hours(&|hour| seen.hours.contains(&hour) && !weather.weather.contains_key(&hour));
    let counted = hours(&|hour| seen.hours.contains(&hour) && weather.weather.contains_key(&hour));
    if counted.is_empty() {
        bail!("no hour of the period has both aircraft and weather");
    }
    add_hours(summary, &counted, &missing, &without_weather);
    let sets = Sets::of(counted.iter().copied(), &flows, |hour| {
        fixed.zone.part(hour) == Part::Night
    });
    add_flows(summary, &sets, counted.len());

    let proxies: BTreeMap<u32, Result<Proxy, Unknown>> = flights
        .iter()
        .map(|flight| flight.address)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|address| {
            let proxy = fixed.substitutions.proxy(registry, address, fixed.aircraft);
            // The tables hold no helicopter: the registers give the type of another aircraft.
            let is_wrong = proxy.is_ok() && seen.rotorcraft.contains(&address);
            (address, if is_wrong { Err(Unknown::Type) } else { proxy })
        })
        .collect();
    add_traffic(summary, fixed, &flights, &of_flights, &proxies);
    summary.add(
        "The flights left out for their positions",
        ["Why", "Flights"],
        [[
            "Altitudes that do not agree, a sign of false positions".to_owned(),
            falsified.to_string(),
        ]],
    );

    let hours: BTreeMap<Hour, HourOf> = counted
        .iter()
        .map(|hour| {
            let set = sets.of[hour];
            let map = energy_map(set, fixed.zone.part(*hour));
            (*hour, HourOf::new(weather.weather[hour], map, set))
        })
        .collect();
    let told = Mutex::new(Vec::new());
    let segments = |exposure: &Exposure, tables: Tables, i: usize| {
        let flight: &Flight = &flights[i];
        let proxy = proxies[&flight.address].as_ref().ok()?;
        let aircraft = &fixed.aircraft[&proxy.name];
        if !aircraft.is_usable() {
            return None;
        }
        let source = Source {
            aircraft,
            corrections: fixed.substitutions.corrections(proxy, tables),
            trips: seen.trips.get(&flight.address).map_or(&[], |trips| trips),
            weather: &weather.weather,
        };
        let states = flight.states(fixed.grid, fixed.terrain, &lines);
        let (up, down) = movements::of(&states);
        let sound = source.sound(&states, up, down);
        let segments = path::segments(&states, &sound, up, down, fixed.terrain);
        let is_told = tables == fixed.tables[0];
        for (listener, to) in fixed.listeners.iter().enumerate().filter(|_| is_told) {
            let passes = exposure.passes_at(aircraft, &segments, to.at, to.cell);
            told.lock()
                .unwrap()
                .extend(passes.into_iter().map(|pass| Told {
                    listener,
                    pass,
                    address: flight.address,
                    proxy: proxy.name.clone(),
                }));
        }
        Some((aircraft, segments))
    };
    // One table after the other, for the memory. The levels decide how far a sound is followed and where a pass ends: the maps
    // of a table cannot be drawn from those of another.
    let maps = |tables: Tables| -> Result<Vec<Map>> {
        let progress = Progress::begin(match tables {
            Tables::Official => "Computing the sound, by the official noise tables",
            Tables::Calibrated => "Computing the sound, by the calibrated noise tables",
        });
        let exposure = Exposure::new(
            fixed.grid,
            fixed.terrain,
            &hours,
            sets.sets.len(),
            fixed.is_fast,
        );
        let segments = |i: usize| segments(&exposure, tables, i);
        match fixed.card {
            Some(card) => exposure.add_all_by(card, flights.len(), &progress, segments)?,
            None => exposure.add_all(flights.len(), &progress, segments),
        }
        progress.end();
        Ok(sets.maps(&exposure, fixed.grid.len()))
    };
    let maps = fixed.tables.iter().map(|tables| maps(*tables));
    Ok(Computed {
        maps: maps.collect::<Result<_>>()?,
        reception,
        told: told.into_inner().unwrap(),
    })
}

fn percent(part: usize, of: usize) -> String {
    format!("{:.0} %", 100.0 * part as f64 / of.max(1) as f64)
}

/// The hours counted, and those left out, by name.
fn add_hours(summary: &mut Summary, counted: &[Hour], missing: &[Hour], without_weather: &[Hour]) {
    let named = |what: &str, hours: &[Hour]| {
        let names: Vec<String> = hours.iter().map(Hour::to_string).collect();
        [what.to_owned(), hours.len().to_string(), names.join(", ")]
    };
    summary.add(
        "The hours",
        ["Hours (UTC)", "Number", "Which"],
        [
            [
                "Counted".to_owned(),
                counted.len().to_string(),
                String::new(),
            ],
            named("Left out: no aircraft received anywhere", missing),
            named("Left out: no weather", without_weather),
        ],
    );
}

fn add_flows(summary: &mut Summary, sets: &Sets, hours: usize) {
    let rare = sets
        .rare
        .iter()
        .map(|(name, count)| (format!("{name}, among the other flows"), *count));
    let sets = sets.sets.iter().map(|set| (set.name.clone(), set.hours));
    summary.add(
        "The flows: the directions of the take-offs and of the landings",
        ["Flows used in an hour", "Hours", "Share"],
        sets.chain(rare)
            .map(|(name, count)| [name, count.to_string(), percent(count, hours)]),
    );
}

/// Aircraft, flights and positions in flight.
type Traffic = (BTreeSet<u32>, usize, usize);

/// The flights, the share of those without noise data, and the types that lack them.
fn add_traffic(
    summary: &mut Summary,
    fixed: &Fixed,
    flights: &[Flight],
    of_flights: &[(Vec<Direction>, usize)],
    proxies: &BTreeMap<u32, Result<Proxy, Unknown>>,
) {
    /// The types named, the most seen; the others are told together.
    const NAMED: usize = 20;
    let mut by_reason: BTreeMap<&str, Traffic> = BTreeMap::new();
    let mut by_type: BTreeMap<&str, Traffic> = BTreeMap::new();
    for (flight, (_, points)) in flights.iter().zip(of_flights) {
        let proxy = &proxies[&flight.address];
        let add = |traffic: &mut Traffic| {
            traffic.0.insert(flight.address);
            traffic.1 += 1;
            traffic.2 += points;
        };
        add(by_reason.entry(reason(proxy, fixed.aircraft)).or_default());
        if let Err(Unknown::Proxy(designator)) = proxy {
            add(by_type.entry(designator).or_default());
        }
    }
    let all: usize = by_reason.values().map(|(_, _, points)| points).sum();
    let told = |name: &str, (aircraft, flights, _): &Traffic, share: String| {
        [
            name.to_owned(),
            aircraft.len().to_string(),
            flights.to_string(),
            share,
        ]
    };
    let heading = |first| {
        [
            first,
            "Number",
            "Flights",
            "Share of the positions in flight",
        ]
    };
    summary.add(
        "The traffic, on the map and up to 30 km around it",
        heading("Aircraft"),
        by_reason
            .iter()
            .map(|(reason, traffic)| told(reason, traffic, percent(traffic.2, all))),
    );
    let mut types: Vec<(&str, Traffic)> = by_type.into_iter().collect();
    types.sort_by_key(|(_, traffic)| Reverse(traffic.2));
    let others = types.split_off(types.len().min(NAMED));
    let tenths = |points: usize| format!("{:.1} %", 100.0 * points as f64 / all.max(1) as f64);
    let mut rows: Vec<_> = types
        .iter()
        .map(|(name, traffic)| told(name, traffic, tenths(traffic.2)))
        .collect();
    if !others.is_empty() {
        let name = format!("Others, {}", others.len());
        let mut together = Traffic::default();
        for (_, (aircraft, flights, points)) in others {
            together.0.extend(aircraft);
            together.1 += flights;
            together.2 += points;
        }
        rows.push(told(&name, &together, tenths(together.2)));
    }
    summary.add(
        "The types left out for want of noise data",
        heading("Type"),
        rows,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anp;
    use crate::place::LatLon;
    use crate::source::tests::STILL;
    use crate::trace::{Point, Reading};
    use crate::types::TypeOfTrace;

    const AT: LatLon = LatLon {
        lat: 48.0,
        lon: 11.8,
    };

    /// Points towards the east, one every 5 s, 400 m apart, at these heights in feet; 0 on the ground.
    fn points(seconds: i64, heights: impl Iterator<Item = f64>) -> Vec<Point> {
        let point = |(i, feet): (usize, f64)| Point {
            ms: (seconds + i as i64 * 5) * 1_000,
            lat: AT.lat,
            lon: AT.lon - 0.05 + i as f64 * 0.005_37,
            on_ground: feet == 0.0,
            pressure_altitude: Some(feet as f32).into(),
            geometric_altitude: Some(feet as f32).into(),
            // A speed in flight that repeats the last one on the ground is not believed.
            ground_speed: Some(if feet == 0.0 { 100.0 } else { 155.5 }).into(),
            track: Some(90.0).into(),
            vertical_rate: Reading::NONE,
            callsign: 0,
        };
        heights.enumerate().map(point).collect()
    }

    #[test]
    fn the_flights_are_counted_by_what_is_known_of_them() {
        let grid = Grid::new(AT, 12, 500);
        let terrain = Terrain::flat(&grid);
        let aircraft = anp::aircraft();
        let substitutions = Substitutions::read(&aircraft);
        let period = Period {
            first: Hour(0),
            last: Hour(2),
        };
        let zone = Zone::of(AT, period).unwrap();
        let below = grid.plane.project(LatLon { lon: 11.85, ..AT });
        let listeners = [Listener {
            name: "Below".to_owned(),
            at: below,
            cell: grid.cell_at(below).unwrap(),
        }];
        let fixed = Fixed {
            grid: &grid,
            terrain: &terrain,
            period,
            zone: &zone,
            aircraft: &aircraft,
            substitutions: &substitutions,
            tables: &[Tables::Official, Tables::Calibrated],
            listeners: &listeners,
            is_fast: false,
            card: None,
        };
        // Three take-offs of an A320, with 34 points in flight each.
        let climb = || (0..40).map(|i| (f64::from(i) - 5.0).max(0.0) * 130.0);
        let level = |feet: f64, count: usize| std::iter::repeat_n(feet, count);
        let mut near: BTreeMap<u32, Vec<Point>> = (1..=3)
            .map(|i| (i, points(i64::from(i) * 600, climb())))
            .collect();
        let mut types: BTreeMap<u32, String> = (1..=3).map(|i| (i, "A320".to_owned())).collect();
        // One without a type, too high to count; a helicopter under the type of an aeroplane; one the method cannot use.
        near.insert(4, points(0, level(45_000.0, 40)));
        near.insert(5, points(0, level(3_000.0, 10)));
        types.insert(5, "A320".to_owned());
        near.insert(6, points(0, level(3_000.0, 20)));
        types.insert(6, "PA28".to_owned());
        // 22 types without noise data, of 1 to 22 points.
        for i in 1..=22 {
            near.insert(100 + i, points(0, level(3_000.0, i as usize)));
            types.insert(100 + i, format!("ZZ{i:02}"));
        }
        let register = std::env::temp_dir().join(format!("overflight-maps-{}", std::process::id()));
        std::fs::write(&register, "icao24,typecode,model,registration\n").unwrap();
        let types = types.into_iter().map(|(address, designator)| {
            let registration = None;
            (
                address,
                TypeOfTrace {
                    designator,
                    registration,
                },
            )
        });
        let registry = Registry::read(&register, types.collect(), |_, _| false).unwrap();
        std::fs::remove_file(&register).unwrap();
        let seen = Observations {
            near,
            rotorcraft: BTreeSet::from([5]),
            hours: BTreeSet::from([Hour(0), Hour(2)]),
            ..Observations::default()
        };
        let weather = weather::Hours {
            weather: BTreeMap::from([(Hour(0), STILL), (Hour(1), STILL)]),
            borrowed: BTreeMap::new(),
        };
        let mut summary = Summary::new(String::new());
        let computed = maps(&fixed, seen, &registry, weather, &mut summary).unwrap();

        let html = summary.html();
        let row = |cells: &[&str]| {
            let cells: Vec<String> = cells
                .iter()
                .map(|cell| format!("<td>{cell}</td>"))
                .collect();
            let row = format!("<tr>{}</tr>", cells.concat());
            assert!(html.contains(&row), "{row}\n{html}");
        };
        row(&["Counted", "1", ""]);
        row(&[
            "Left out: no aircraft received anywhere",
            "1",
            "1970-01-01T01",
        ]);
        row(&["Left out: no weather", "1", "1970-01-01T02"]);
        row(&["Flow 090°", "1", "100 %"]);
        // Of 385 points: 3 × 34, 0 and 10, 20, then 1 + 2 + … + 22.
        row(&["Counted, by a published table", "3", "3", "26 %"]);
        row(&["Left out, type not known", "2", "2", "3 %"]);
        row(&[
            "Left out, noise data the method cannot use",
            "1",
            "1",
            "5 %",
        ]);
        row(&["Left out, no noise data for the type", "22", "22", "66 %"]);
        row(&["ZZ22", "1", "1", "5.7 %"]);
        row(&["ZZ03", "1", "1", "0.8 %"]);
        row(&["Others, 2", "2", "2", "0.8 %"]);
        assert!(!html.contains("ZZ02"));

        // By each of the tables, the map of the period and that of the flow: the hour is one of the night.
        assert_eq!(computed.maps.len(), 2);
        for maps in &computed.maps {
            assert_eq!(maps.len(), 2);
            for map in maps {
                assert_eq!((map.hours, map.nights), (1, 1));
                assert_eq!(map.passes[0][listeners[0].cell], 3);
                assert!(map.lnight[listeners[0].cell] > 50.0);
            }
        }
        // Only by the first tables.
        assert_eq!(computed.told.len(), 3);
        let energy: f64 = computed.told.iter().map(|told| told.pass.energy).sum();
        let mean = 10.0 * libm::log10(energy / 3_600.0);
        let [official, calibrated] = [0, 1].map(|i| computed.maps[i][0].laeq[listeners[0].cell]);
        // Stations add 5.1 dB to the departures of this aircraft.
        assert!((mean - official).abs() < 1.5 && (calibrated - official - 5.1).abs() < 0.2);
        let mut addresses: Vec<u32> = computed.told.iter().map(|told| told.address).collect();
        addresses.sort_unstable();
        assert_eq!(addresses, [1, 2, 3]);
        assert_eq!(computed.reception.len(), grid.len());
    }
}
