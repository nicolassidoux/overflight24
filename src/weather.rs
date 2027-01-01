//! The weather of each hour, from the observations of the stations around the place (NOAA GHCNh).

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, bail};
use jiff::civil::DateTime;

use crate::air::{Weather, Wind, pressure_of_qnh, saturation};
use crate::inputs::{Station, WEATHER_GAP_H};
use crate::time::{Day, Hour, Period};

/// The weather of a day may still come so long after it.
pub const LATE_DAYS: i64 = 15;

/// The weather of the hours that have one, and the number that each station but the nearest gives, by its identifier.
pub struct Hours {
    pub weather: BTreeMap<Hour, Weather>,
    pub borrowed: BTreeMap<String, usize>,
}

/// A temperature or a wind this far from those just before and after is wrong, in °C and in m/s. Chosen by us: see
/// `docs/METHOD.md`.
const SPIKE_C: f64 = 15.0;
const SPIKE_WIND: f64 = 20.0;

/// A quantity as observed: instants in milliseconds, in their order.
type Series<T> = Vec<(i64, T)>;

#[derive(Default)]
struct Observations {
    elevation: Option<f64>,
    celsius: Series<f64>,
    dew_point: Series<f64>,
    pressure: Series<f64>,
    wind: Series<Wind>,
}

/// Each hour takes the nearest station that gives all it needs.
pub fn read(stations: &[Station], period: Period) -> Result<Hours> {
    let mut hours = Hours {
        weather: BTreeMap::new(),
        borrowed: BTreeMap::new(),
    };
    for (rank, station) in stations.iter().enumerate() {
        let mut observed = Observations::default();
        for file in &station.files {
            observed
                .read(&file.path)
                .with_context(|| file.path.display().to_string())?;
        }
        observed.sort();
        for hour in (period.first.0..=period.last.0).map(Hour) {
            if !hours.weather.contains_key(&hour)
                && let Some(weather) = observed.at(hour)
            {
                hours.weather.insert(hour, weather);
                if rank > 0 {
                    *hours.borrowed.entry(station.id.clone()).or_default() += 1;
                }
            }
        }
    }
    Ok(hours)
}

impl Hours {
    /// Refuses a period whose last hours are too recent to have their weather, which comes some days late.
    pub fn check_end(&self, period: Period, today: Day) -> Result<()> {
        let known = self.weather.last_key_value().map(|(hour, _)| *hour);
        if known == Some(period.last) || today.0 - period.last.day().0 > LATE_DAYS {
            return Ok(());
        }
        match known {
            Some(hour) => bail!(
                "the weather is known up to {hour} for now: end the period there with --to, or wait"
            ),
            None => bail!("the weather of this period is not known yet: it comes some days late"),
        }
    }
}

/// Whether a value is kept, by the quality code its source gives: a code of unknown meaning is not a good one.
fn is_good(source: &str, code: &str) -> bool {
    let good: &[&str] = match source {
        "313" | "314" | "315" | "322" | "335" | "343" | "344" | "346" => &[
            "0", "1", "2", "4", "5", "6", "9", "A", "U", "P", "I", "M", "R",
        ],
        "220" | "221" | "222" | "223" | "347" | "348" => &["0", "1", "2", "4"],
        "345" => &["0", "1"],
        _ => &[],
    };
    code.is_empty() || good.contains(&code)
}

impl Observations {
    fn read(&mut self, path: &Path) -> Result<()> {
        let mut file = csv::ReaderBuilder::new()
            .delimiter(b'|')
            .quoting(false)
            .from_reader(File::open(path)?);
        let header = file.headers()?.clone();
        let column = |name: &str| {
            header
                .iter()
                .position(|h| h == name)
                .with_context(|| format!("no column {name}"))
        };
        let quantity = |name: &str| -> Result<[usize; 3]> {
            Ok([
                column(name)?,
                column(&format!("{name}_Quality_Code"))?,
                column(&format!("{name}_Source_Code"))?,
            ])
        };
        let (date, elevation) = (column("DATE")?, column("ELEVATION")?);
        let celsius = quantity("temperature")?;
        let dew_point = quantity("dew_point_temperature")?;
        let (pressure, qnh) = (quantity("station_level_pressure")?, quantity("altimeter")?);
        let (speed, from) = (quantity("wind_speed")?, quantity("wind_direction")?);
        for row in file.records() {
            let row = row?;
            let of_row = || format!("line {}", row.position().map_or(0, |at| at.line()));
            let value = |[value, code, source]: [usize; 3]| -> Result<Option<f64>> {
                if row[value].is_empty() || !is_good(&row[source], &row[code]) {
                    return Ok(None);
                }
                let number: f64 = row[value].parse().with_context(of_row)?;
                Ok(Some(number))
            };
            let instant: DateTime = row[date].parse().with_context(of_row)?;
            let ms = instant
                .to_zoned(jiff::tz::TimeZone::UTC)?
                .timestamp()
                .as_millisecond();
            let here: f64 = row[elevation].parse().with_context(of_row)?;
            if *self.elevation.get_or_insert(here) != here {
                bail!("{}: the station moved", of_row());
            }
            self.celsius.extend(value(celsius)?.map(|t| (ms, t)));
            self.dew_point.extend(value(dew_point)?.map(|t| (ms, t)));
            let measured = value(pressure)?;
            let of_qnh =
                || Ok::<_, anyhow::Error>(value(qnh)?.map(|qnh| pressure_of_qnh(qnh, here)));
            self.pressure.extend(
                measured
                    .map_or_else(of_qnh, |p| Ok(Some(p)))?
                    .map(|p| (ms, p)),
            );
            // 999 is a wind that varies; 0, with a speed, no direction.
            let from = value(from)?.filter(|from| *from != 999.0 && *from != 0.0);
            if from.is_some_and(|from| !(0.0..=360.0).contains(&from)) {
                bail!("{}: a wind from {from:?}°", of_row());
            }
            let wind = |speed: f64| Wind {
                speed,
                from: from.filter(|_| speed > 0.0),
            };
            self.wind
                .extend(value(speed)?.map(|speed| (ms, wind(speed))));
        }
        Ok(())
    }

    fn sort(&mut self) {
        settle(&mut self.celsius);
        settle(&mut self.dew_point);
        settle(&mut self.pressure);
        settle(&mut self.wind);
        drop_spikes(&mut self.celsius, SPIKE_C, |celsius| celsius);
        drop_spikes(&mut self.dew_point, SPIKE_C, |celsius| celsius);
        drop_spikes(&mut self.wind, SPIKE_WIND, |wind| wind.speed);
    }

    fn at(&self, hour: Hour) -> Option<Weather> {
        let linear = |a: f64, b: f64, w: f64| a + (b - a) * w;
        let celsius = middle(&self.celsius, hour, linear)?;
        let dew_point = middle(&self.dew_point, hour, linear)?;
        Some(Weather {
            celsius,
            humidity: (100.0 * saturation(dew_point) / saturation(celsius)).min(100.0),
            pressure: middle(&self.pressure, hour, linear)?,
            wind: middle(&self.wind, hour, between)?,
            elevation: self.elevation?,
        })
    }
}

/// Puts a series in the order of time. An instant given twice keeps its value if both agree, and is left out if not.
fn settle<T: Copy + PartialEq>(series: &mut Series<T>) {
    series.sort_by_key(|(ms, _)| *ms);
    *series = series
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|same| same.iter().all(|(_, value)| *value == same[0].1))
        .map(|same| same[0])
        .collect();
}

/// Drops the values that leave those just before and just after, which agree, by more than `most`: no weather does it. A wrong
/// value is not always flagged.
fn drop_spikes<T: Copy>(series: &mut Series<T>, most: f64, value: impl Fn(T) -> f64) {
    let far = |a: T, b: T| (value(a) - value(b)).abs() > most;
    let is_spike = |around: &[(i64, T)]| {
        let [(from, before), (_, this), (to, after)] = *around else {
            return false;
        };
        let is_near = to - from <= WEATHER_GAP_H * 3_600_000;
        is_near && far(this, before) && far(this, after) && !far(before, after)
    };
    let spikes: Vec<i64> = series
        .windows(3)
        .filter(|around| is_spike(around))
        .map(|around| around[1].0)
        .collect();
    series.retain(|(ms, _)| spikes.binary_search(ms).is_err());
}

/// The value at the middle of an hour, between the observations around it, if they are near enough.
fn middle<T: Copy>(series: &Series<T>, hour: Hour, between: impl Fn(T, T, f64) -> T) -> Option<T> {
    let ms = hour.0 * 3_600_000 + 1_800_000;
    let after = series.partition_point(|(at, _)| *at <= ms);
    let (before, a) = series[after.checked_sub(1)?];
    if before == ms {
        return Some(a);
    }
    let (after, b) = *series.get(after)?;
    let gap = after - before;
    (gap <= WEATHER_GAP_H * 3_600_000).then(|| between(a, b, (ms - before) as f64 / gap as f64))
}

/// A wind between two: by its components, or by its speed alone if one has no direction.
fn between(a: Wind, b: Wind, w: f64) -> Wind {
    let (Some(from_a), Some(from_b)) = (a.from, b.from) else {
        return Wind {
            speed: a.speed + (b.speed - a.speed) * w,
            from: None,
        };
    };
    let part = |of: fn(f64) -> f64| {
        let (a, b) = (
            a.speed * of(from_a.to_radians()),
            b.speed * of(from_b.to_radians()),
        );
        a + (b - a) * w
    };
    let (east, north) = (part(libm::sin), part(libm::cos));
    let speed = libm::hypot(east, north);
    Wind {
        speed,
        from: (speed > 0.0).then(|| libm::atan2(east, north).to_degrees().rem_euclid(360.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_hour_is_read_at_its_middle_between_near_observations() {
        let series = vec![(0, 10.0), (3_600_000, 20.0), (30_000_000, 30.0)];
        let linear = |a: f64, b: f64, w: f64| a + (b - a) * w;
        assert_eq!(middle(&series, Hour(0), linear), Some(15.0));
        // Over 6 hours apart, or after the last.
        assert_eq!(middle(&series, Hour(2), linear), None);
        assert_eq!(middle(&series, Hour(9), linear), None);
        let hours = |hours: i64| hours * 3_600_000;
        assert_eq!(
            middle(&vec![(hours(5), 10.0), (hours(9), 18.0)], Hour(6), linear),
            Some(13.0)
        );
        assert_eq!(
            middle(&vec![(hours(5), 10.0), (hours(11), 16.0)], Hour(7), linear),
            Some(12.5)
        );
    }

    #[test]
    fn a_value_far_from_those_around_it_is_left_out() {
        let kept = |values: &[(i64, f64)]| {
            let hours = values
                .iter()
                .map(|(hour, value)| (hour * 3_600_000, *value));
            let mut series = hours.collect();
            drop_spikes(&mut series, 15.0, |value| value);
            series.iter().map(|(_, value)| *value).collect::<Vec<_>>()
        };
        // Straumsvik, 4 June 2026.
        assert_eq!(kept(&[(17, 11.3), (18, 51.8), (19, 11.1)]), [11.3, 11.1]);
        assert_eq!(kept(&[(1, 11.0), (2, -5.0), (3, 11.0)]), [11.0, 11.0]);
        // Just near enough, a change that lasts, and values too far apart in time.
        for values in [
            [(1, 10.0), (2, 25.0), (3, 10.0)],
            [(1, 10.0), (2, 30.0), (3, 30.0)],
            [(1, 10.0), (2, 30.0), (8, 10.0)],
        ] {
            assert_eq!(kept(&values), values.map(|(_, value)| value));
        }
        assert_eq!(kept(&[(1, 10.0), (2, 30.0), (7, 10.0)]), [10.0, 10.0]);
        assert_eq!(kept(&[(1, 10.0)]), [10.0]);
    }

    #[test]
    fn a_wind_turns_through_the_north() {
        let wind = |from| Wind {
            speed: 5.0,
            from: Some(from),
        };
        let turned = between(wind(350.0), wind(10.0), 0.5);
        assert!(
            turned
                .from
                .is_some_and(|from| !(1e-9..=360.0 - 1e-9).contains(&from)),
            "{turned:?}"
        );
        assert_eq!(
            between(
                wind(350.0),
                Wind {
                    speed: 7.0,
                    from: None
                },
                0.5
            ),
            Wind {
                speed: 6.0,
                from: None
            }
        );
        let calm = Wind {
            speed: 0.0,
            from: Some(90.0),
        };
        assert_eq!(between(calm, calm, 0.5).from, None);
    }

    #[test]
    fn the_rows_of_a_station_are_put_in_order_with_their_winds() {
        let names = [
            "temperature",
            "dew_point_temperature",
            "station_level_pressure",
            "altimeter",
            "wind_speed",
            "wind_direction",
        ];
        let header = names.map(|n| format!("{n}|{n}_Quality_Code|{n}_Source_Code"));
        // Each row: the hour, the temperature, the speed and the direction of the wind.
        let read = |rows: &[(i64, f64, f64, f64)]| {
            let mut text = format!("DATE|ELEVATION|{}\n", header.join("|"));
            for (hour, celsius, speed, from) in rows {
                text += &format!(
                    "1970-01-01T{hour:02}:00:00|500|{celsius}|1|343|5|1|343|950|1|343||||{speed}|1|343|{from}|1|343\n"
                );
            }
            let name = format!("overflight-station-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, text).unwrap();
            let mut observed = Observations::default();
            let done = observed.read(&path);
            std::fs::remove_file(path).unwrap();
            observed.sort();
            done.map(|()| observed)
        };
        let observed = read(&[
            (4, 14.0, 2.0, 0.0),
            (2, 14.0, 4.0, 90.0),
            (3, 14.0, 0.0, 90.0),
            (5, 14.0, 2.0, 999.0),
            (1, 10.0, 2.0, 90.0),
        ])
        .unwrap();
        // A calm, a direction of 0 and one of 999 have none.
        let winds: Vec<_> = observed
            .wind
            .iter()
            .map(|(_, wind)| (wind.speed, wind.from))
            .collect();
        let east = Some(90.0);
        assert_eq!(
            winds,
            [
                (2.0, east),
                (4.0, east),
                (0.0, None),
                (2.0, None),
                (2.0, None)
            ]
        );
        let weather = observed.at(Hour(1)).unwrap();
        assert_eq!((weather.celsius, weather.pressure), (12.0, 950.0));
        assert!((weather.wind.speed - 3.0).abs() < 1e-9);
        assert!(read(&[(1, 10.0, 2.0, 370.0)]).is_err());
    }

    #[test]
    fn a_quality_code_is_read_by_its_source() {
        assert!(is_good("343", "") && is_good("343", "5") && !is_good("220", "5"));
        // A failed check of GHCNh itself, then a code and a source not known.
        assert!(is_good("220", "4") && is_good("345", "1") && !is_good("345", "2"));
        assert!(!is_good("343", "k") && !is_good("343", "3") && !is_good("999", "1"));
    }

    #[test]
    fn an_instant_given_twice_is_left_out_unless_both_agree() {
        let mut series = vec![(2, 1.0), (1, 5.0), (3, 7.0), (2, 9.0), (3, 7.0)];
        settle(&mut series);
        assert_eq!(series, [(1, 5.0), (3, 7.0)]);
    }

    #[test]
    fn a_period_too_recent_is_refused_and_a_hole_in_an_old_one_is_not() {
        let period = Period {
            first: Hour(0),
            last: Hour(47),
        };
        let weather = |hours: i64| Hours {
            weather: (0..hours)
                .map(|hour| (Hour(hour), crate::source::tests::STILL))
                .collect(),
            borrowed: BTreeMap::new(),
        };
        assert!(weather(48).check_end(period, Day(3)).is_ok());
        let refusal = weather(30).check_end(period, Day(3)).unwrap_err();
        assert!(refusal.to_string().contains("1970-01-02T05"), "{refusal}");
        assert!(weather(0).check_end(period, Day(3)).is_err());
        assert!(weather(30).check_end(period, Day(40)).is_ok());
        // The last day is 1: it may come 15 days late.
        assert!(weather(30).check_end(period, Day(16)).is_err());
        assert!(weather(30).check_end(period, Day(17)).is_ok());
    }

    #[test]
    fn an_hour_the_nearest_station_lacks_is_borrowed() {
        let folder =
            std::env::temp_dir().join(format!("overflight-weather-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let names = [
            "temperature",
            "dew_point_temperature",
            "station_level_pressure",
            "altimeter",
            "wind_speed",
            "wind_direction",
        ];
        let header = names.map(|n| format!("{n}|{n}_Quality_Code|{n}_Source_Code"));
        let station = |id: &str, hours: std::ops::Range<i64>, celsius: f64| {
            let mut text = format!("DATE|ELEVATION|{}\n", header.join("|"));
            for hour in hours {
                // Without a measured pressure, that of the altimeter; 999 is a wind without direction.
                text += &format!(
                    "1970-01-01T{hour:02}:00:00|500|{celsius}|1|343|5|1|343||||1013.25|1|343|3|1|343|999|1|343\n"
                );
            }
            let path = folder.join(id);
            std::fs::write(&path, text).unwrap();
            Station {
                id: id.to_owned(),
                name: String::new(),
                km: 0.0,
                files: vec![crate::inputs::Download::kept(path)],
            }
        };
        let period = Period {
            first: Hour(0),
            last: Hour(9),
        };
        let found = read(
            &[station("A", 0..5, 10.0), station("B", 0..11, 20.0)],
            period,
        );
        std::fs::remove_dir_all(&folder).unwrap();
        let found = found.unwrap();
        assert_eq!(found.borrowed, BTreeMap::from([("B".to_owned(), 6)]));
        let (own, other) = (found.weather[&Hour(3)], found.weather[&Hour(4)]);
        assert_eq!(
            (own.celsius, other.celsius, own.wind.speed, own.wind.from),
            (10.0, 20.0, 3.0, None)
        );
        assert!(
            (own.pressure - 954.6).abs() < 0.1 && (own.humidity - 71.0).abs() < 1.0,
            "{own:?}"
        );
    }
}
