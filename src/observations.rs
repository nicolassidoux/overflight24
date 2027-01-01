//! What the archives of the days say, read once: the points near the map, the trips and the types of the aircraft.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use rayon::prelude::*;

use crate::archive::{Archive, Entry};
use crate::grid::Grid;
use crate::heatmap;
use crate::inputs::{Inputs, MARGIN_KM};
use crate::place::LatLon;
use crate::storage::Storage;
use crate::time::{Day, Hour, Period};
use crate::trace::{self, Point, Reading};
use crate::tracks;
use crate::trips::{Follower, Trip};
use crate::types::TypeOfTrace;

/// The heatmaps give a position every 10 s, but not every position: an aircraft is taken for one that came near if they show
/// it this much further, in km. A choice of the project, from a measure (`docs/METHOD.md`, section 2).
const SPARE_KM: f64 = 70.0;
/// The threads that read the headers of the archives: each waits for the disk, which serves many small reads together. Chosen
/// by us: a SATA disk takes 32 requests at once.
const HEADERS_AT_ONCE: usize = 32;

#[derive(Default)]
pub struct Observations {
    /// The points near the map, by address, in the order of time.
    pub near: BTreeMap<u32, Vec<Point>>,
    /// The trips of these aircraft, from anywhere, by address, in the order of time.
    pub trips: BTreeMap<u32, Vec<Trip>>,
    /// The type the traces give last.
    pub types: BTreeMap<u32, TypeOfTrace>,
    /// Those that say they are helicopters.
    pub rotorcraft: BTreeSet<u32>,
    /// The hours of the period in which an aircraft was seen, anywhere.
    pub hours: BTreeSet<Hour>,
}

impl Observations {
    /// Whether an aircraft sent a callsign near the map.
    pub fn sent(&self, address: u32, callsign: u64) -> bool {
        let points = self.near.get(&address);
        points.is_some_and(|points| points.iter().any(|point| point.callsign == callsign))
    }
}

/// The surroundings of the map, where aircraft are followed.
struct Near<'a> {
    grid: &'a Grid,
    centre: LatLon,
    /// A box around them, in degrees, which spares most projections.
    half: LatLon,
    radius: f64,
}

impl<'a> Near<'a> {
    /// What is within `radius` metres of the centre of the map.
    fn within(radius: f64, grid: &'a Grid, centre: LatLon) -> Self {
        // A degree is never under 110 km; the parallels are the shortest on the side of the pole.
        let lat = radius / 110_000.0;
        let lon = lat / libm::cos((centre.lat.abs() + lat).min(89.0).to_radians());
        Self {
            grid,
            centre,
            half: LatLon { lat, lon },
            radius,
        }
    }

    fn holds(&self, at: LatLon) -> bool {
        let across = (at.lon - self.centre.lon + 180.0).rem_euclid(360.0) - 180.0;
        (at.lat - self.centre.lat).abs() <= self.half.lat
            && across.abs() <= self.half.lon
            && self.grid.centre.distance(self.grid.plane.project(at)) <= self.radius
    }
}

/// What a thread draws from the traces of a day.
#[derive(Default)]
struct Drawn {
    near: Vec<(u32, Vec<Point>)>,
    types: Vec<(u32, TypeOfTrace)>,
    rotorcraft: Vec<u32>,
    hours: BTreeSet<Hour>,
    points: usize,
}

/// The aircraft the heatmaps of the days of the period show near the map, and its hours in which they show any. Refuses
/// heatmaps that are not whole.
fn shown(
    days: &BTreeMap<Day, Archive>,
    near: &Near,
    period: Period,
    jobs: usize,
) -> Result<(BTreeSet<u32>, BTreeSet<Hour>)> {
    type Shown = (BTreeSet<u32>, BTreeSet<Hour>);
    let mut all = Shown::default();
    let days = days.range(period.first.day()..=period.last.day());
    for (day, archive) in days.clone() {
        let files: BTreeSet<u32> = archive
            .contents
            .heatmaps
            .iter()
            .map(|entry| entry.key)
            .collect();
        if !files.into_iter().eq(0..heatmap::FILES) {
            bail!("{day} lacks heatmaps");
        }
    }
    for (day, archive) in days {
        let look = |(aircraft, hours): &mut Shown, half_hour: u32, plain: &[u8]| {
            let half_hour = day.0 * i64::from(heatmap::FILES) + i64::from(half_hour);
            let mut last = None;
            heatmap::read(plain, half_hour, |address, ms, at| {
                let hour = Hour::of(ms);
                if last.replace(hour) != Some(hour) {
                    hours.insert(hour);
                }
                if near.holds(at) {
                    aircraft.insert(address);
                }
            })
        };
        let parts = archive.read(&archive.contents.heatmaps, jobs, Shown::default, look);
        for (aircraft, hours) in parts.with_context(|| day.to_string())? {
            all.0.extend(aircraft);
            all.1.extend(hours);
        }
    }
    all.1
        .retain(|hour| (period.first..=period.last).contains(hour));
    Ok(all)
}

/// Reads the days in their order; the aircraft of a day are shared by the threads.
/// The heatmaps of all the days tell first which aircraft are worth reading.
pub fn read(
    inputs: &Inputs,
    storage: &Storage,
    grid: &Grid,
    at: LatLon,
    period: Period,
    jobs: usize,
) -> Result<Observations> {
    let mut found = Observations::default();
    let radius = grid.radius + f64::from(MARGIN_KM) * 1000.0;
    let near = Near::within(radius, grid, at);
    let named = |day: Day| format!("the archive of {day}, in {}", storage.day(day).display());
    let open = |day: Day| {
        let paths = inputs.days[&day].iter().map(|file| file.path.clone());
        Archive::open(paths.collect()).with_context(|| named(day))
    };
    let start = Instant::now();
    let opened = inputs
        .days
        .par_iter()
        .map(|(day, _)| Ok((*day, open(*day)?)));
    let days: BTreeMap<Day, Archive> = rayon::ThreadPoolBuilder::new()
        .num_threads(HEADERS_AT_ONCE)
        .build()?
        .install(|| opened.collect::<Result<_>>())?;
    let wider = Near::within(radius + SPARE_KM * 1000.0, grid, at);
    let worth_reading = match shown(&days, &wider, period, jobs) {
        Ok((aircraft, hours)) => {
            println!(
                "  {} aircraft to read, those the heatmaps show near the map, found in {:.0} s",
                aircraft.len(),
                start.elapsed().as_secs_f64()
            );
            found.hours = hours;
            Some(aircraft)
        }
        Err(error) => {
            println!("  {error:#}: every aircraft of the world is read, which takes longer");
            None
        }
    };
    let followers: Mutex<BTreeMap<u32, Follower>> = Mutex::default();
    for (i, (day, archive)) in days.into_iter().enumerate() {
        let start = Instant::now();
        let draw = |drawn: &mut Drawn, address: u32, json: &[u8]| -> Result<()> {
            let mut trace = trace::read(json)?;
            if trace.address != address {
                bail!(
                    "the trace of {address:06x} is that of {:06x}",
                    trace.address
                );
            }
            // A trace may hold some points of the day before or after.
            trace.points.retain(|point| Hour::of(point.ms).day() == day);
            drawn.points += trace.points.len();
            if let Some(designator) = trace.designator.take() {
                let registration = trace.registration.take();
                let entry = TypeOfTrace {
                    designator,
                    registration,
                };
                drawn.types.push((trace.address, entry));
            }
            if trace.is_rotorcraft {
                drawn.rotorcraft.push(trace.address);
            }
            let of_period =
                |point: &&Point| (period.first..=period.last).contains(&Hour::of(point.ms));
            let mut last = None;
            for point in trace.points.iter().filter(of_period) {
                let hour = Hour::of(point.ms);
                if last.replace(hour) != Some(hour) {
                    drawn.hours.insert(hour);
                }
            }
            let is_near = |point: &&Point| {
                near.holds(LatLon {
                    lat: point.lat,
                    lon: point.lon,
                })
            };
            let points: Vec<Point> = trace
                .points
                .iter()
                .filter(of_period)
                .filter(is_near)
                .filter(|p| tracks::is_possible(p))
                .copied()
                .collect();
            if !points.is_empty() {
                drawn.near.push((trace.address, points));
            }
            for point in &mut trace.points {
                if point
                    .pressure_altitude
                    .get()
                    .is_some_and(|feet| !tracks::is_possible_altitude(feet))
                {
                    point.pressure_altitude = Reading::NONE;
                }
            }
            let mut follower = followers
                .lock()
                .unwrap()
                .remove(&trace.address)
                .unwrap_or_default();
            follower.add(&trace.points);
            followers.lock().unwrap().insert(trace.address, follower);
            Ok(())
        };
        let mut traces = archive.contents.traces.clone();
        if let Some(aircraft) = &worth_reading {
            traces.retain(|trace: &Entry| aircraft.contains(&trace.key));
        }
        let mut points = 0;
        let drawn = archive.read(&traces, jobs, Drawn::default, draw);
        for drawn in drawn.with_context(|| named(day))? {
            points += drawn.points;
            found.hours.extend(drawn.hours);
            found.types.extend(drawn.types);
            found.rotorcraft.extend(drawn.rotorcraft);
            for (address, points) in drawn.near {
                found.near.entry(address).or_default().extend(points);
            }
        }
        let end = day.next().0 * 86_400_000;
        for follower in followers.lock().unwrap().values_mut() {
            follower.rest(end);
        }
        let (n, seconds) = (inputs.days.len(), start.elapsed().as_secs_f64());
        println!(
            "  {day}: {:.0} million points in {seconds:.0} s ({} of {n} days)",
            points as f64 / 1e6,
            i + 1
        );
    }
    for (address, follower) in followers.into_inner().unwrap() {
        if found.near.contains_key(&address) {
            found.trips.insert(address, follower.end());
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::{entry, gzip};
    use crate::heatmap::tests::file;
    use crate::inputs::Download;
    use crate::tracks::tests::point;

    #[test]
    fn a_callsign_is_sent_by_its_aircraft_alone() {
        let points = [5, 6].map(|callsign| Point {
            callsign,
            ..point(0, 11.0, 3000.0)
        });
        let seen = Observations {
            near: BTreeMap::from([(1, points.to_vec()), (2, points[..1].to_vec())]),
            ..Observations::default()
        };
        assert!(seen.sent(1, 5) && seen.sent(1, 6) && seen.sent(2, 5));
        assert!(!seen.sent(1, 7) && !seen.sent(2, 6) && !seen.sent(3, 5));
    }

    #[test]
    fn all_that_is_within_the_radius_is_near_and_nothing_else() {
        // The places are found on a sphere, which is up to 0.4 % off. The second beside Greenwich, the third beside the line where the longitude changes its sign.
        for (lat, lon) in [(48.35, 11.79), (-48.35, 0.5), (60.0, 179.9)] {
            let centre = LatLon { lat, lon };
            let grid = Grid::new(centre, 10, 1000);
            let near = Near::within(100_000.0, &grid, centre);
            for degrees in (0..360).map(f64::from) {
                assert!(
                    near.holds(centre.ahead(degrees, 99.5)),
                    "{centre:?} {degrees}"
                );
                assert!(
                    !near.holds(centre.ahead(degrees, 100.8)),
                    "{centre:?} {degrees}"
                );
            }
        }
    }

    #[test]
    fn the_aircraft_shown_near_the_map_are_worth_reading() {
        let centre = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(centre, 10, 1000);
        let near = Near::within(100_000.0, &grid, centre);
        let day = Day(20_000);
        let folder = std::env::temp_dir().join(format!("overflight-shown-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let archive = |half_hours: std::ops::Range<u32>| {
            let mut tar = Vec::new();
            for half_hour in half_hours.clone() {
                // Each half hour, an aircraft of its own 90 km away, and another 110 km away.
                let seen = [(half_hour, 90.0), (1000 + half_hour, 110.0)];
                let seen = seen.map(|(address, km)| (address, centre.ahead(45.0, km)));
                let plain = file(day.0 * 48 + i64::from(half_hour), &seen);
                let name = format!("./heatmap/{half_hour:02}.bin.ttf");
                tar.extend(entry(&name, &gzip(&plain)));
            }
            tar.extend([0; 1024]);
            let path = folder.join(half_hours.len().to_string());
            std::fs::write(&path, tar).unwrap();
            Archive::open(vec![path]).unwrap()
        };
        let first = Hour(day.0 * 24);
        let period = Period {
            first,
            last: Hour(first.0 + 4),
        };
        let shown =
            |days: Vec<(Day, Archive)>| shown(&days.into_iter().collect(), &near, period, 3);
        // The day after the period is there for the trips: its heatmaps do not serve.
        let (aircraft, hours) =
            shown(vec![(day, archive(0..48)), (day.next(), archive(0..0))]).unwrap();
        assert!(aircraft.into_iter().eq(0..48));
        assert!(
            hours
                .into_iter()
                .eq((0..5).map(|hour| Hour(first.0 + hour)))
        );
        let lacking = shown(vec![(day, archive(0..47))]).unwrap_err();
        assert!(lacking.to_string().contains("lacks heatmaps"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A trace, from its points: seconds of the first day, km to the north-east, feet or -1 on the ground.
    fn trace(address: u32, points: &[(i64, f64, f64)]) -> Vec<u8> {
        let points = points.iter().map(|(seconds, km, feet)| {
            let at = CENTRE.ahead(45.0, *km);
            let altitude = if *feet < 0.0 {
                "\"ground\"".to_owned()
            } else {
                feet.to_string()
            };
            format!(
                "[{seconds},{},{},{altitude},250,45,0,0,null,null,null,null,null,null]",
                at.lat, at.lon
            )
        });
        let points = points.collect::<Vec<_>>().join(",");
        let json = format!(
            "{{\"icao\":\"{address:06x}\",\"r\":\"D-X\",\"t\":\"A320\",\"timestamp\":{},\"trace\":[{points}]}}",
            DAY.0 * 86_400
        );
        entry(
            &format!("./traces/00/trace_full_{address:06x}.json"),
            &gzip(json.as_bytes()),
        )
    }

    const DAY: Day = Day(20_000);
    const CENTRE: LatLon = LatLon {
        lat: 48.35,
        lon: 11.79,
    };

    #[test]
    fn the_days_give_the_points_near_the_map_the_trips_and_the_hours() {
        let folder = std::env::temp_dir().join(format!("overflight-read-{}", std::process::id()));
        let storage = Storage::open(&folder).unwrap();
        let hour = |hour: i64| hour * 3600;
        // From the ground, then every 10 s in a climb, 35 km away: within the 30 km around the map of 10 km.
        let mut take_off = vec![(hour(1), 35.0, -1.0)];
        take_off.extend((1..60).map(|i| (hour(1) + i * 10, 35.0, i as f64 * 300.0)));
        let first = [
            trace(1, &take_off),
            // Further than what is followed, though read; alone in its hour.
            trace(2, &[(hour(2) + 60, 45.0, 9_000.0)]),
            // Not shown by the heatmaps near enough: not read.
            trace(3, &[(hour(1), 35.0, 9_000.0)]),
            // Its first point is of the day before, its last of the day after the period.
            trace(
                4,
                &[
                    (-60, 5.0, 9_000.0),
                    (60, 5.0, 9_000.0),
                    (hour(24) + 60, 5.0, 9_000.0),
                ],
            ),
        ];
        let shown = [(1, 100.0), (2, 45.0), (3, 120.0), (4, 5.0)];
        let mut files = BTreeMap::new();
        for (day, traces) in [
            (DAY, first.concat()),
            (DAY.next(), trace(1, &[(hour(25), 5.0, 9_000.0)])),
        ] {
            let mut tar = traces;
            for half_hour in 0..heatmap::FILES {
                // Some at noon; in the third hour, one alone and far away.
                let seen: Vec<_> = match half_hour {
                    24 => shown
                        .map(|(address, km)| (address, CENTRE.ahead(45.0, km)))
                        .to_vec(),
                    6 => vec![(9, CENTRE.ahead(45.0, 3_000.0))],
                    _ => Vec::new(),
                };
                let plain = file(day.0 * 48 + i64::from(half_hour), &seen);
                tar.extend(entry(
                    &format!("./heatmap/{half_hour:02}.bin.ttf"),
                    &gzip(&plain),
                ));
            }
            tar.extend([0; 1024]);
            std::fs::create_dir_all(storage.day(day)).unwrap();
            let path = storage.day(day).join("day.tar.aa");
            std::fs::write(&path, tar).unwrap();
            files.insert(day, vec![Download::kept(path)]);
        }
        let inputs = Inputs {
            days: files,
            absent: Vec::new(),
            terrain: Vec::new(),
            geoid: Download::kept(folder.join("geoid")),
            registry: Download::kept(folder.join("registry")),
            stations: Vec::new(),
        };
        let midnight = Hour(DAY.0 * 24);
        let period = Period {
            first: midnight,
            last: Hour(midnight.0 + 23),
        };
        let grid = Grid::new(CENTRE, 10, 1000);
        let found = read(&inputs, &storage, &grid, CENTRE, period, 2).unwrap();
        let near: Vec<_> = found
            .near
            .iter()
            .map(|(address, points)| (*address, points.len()))
            .collect();
        assert_eq!(near, [(1, 60), (4, 1)]);
        assert!(found.types.into_keys().eq([1, 2, 4]));
        assert!(found.trips.keys().eq([&1, &4]));
        let ms = (DAY.0 * 86_400 + hour(1) + 10) * 1000;
        assert!(found.trips[&1].iter().map(|trip| trip.take_off_ms).eq([ms]));
        // Of the points read, and of what the heatmaps show.
        let hours = found.hours.into_iter().map(|hour| hour.0 - midnight.0);
        assert_eq!(hours.collect::<Vec<_>>(), [0, 1, 2, 3, 12]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
