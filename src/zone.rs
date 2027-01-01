//! The local time of the place, by which the Lden tells the day, the evening and the night.

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::place::LatLon;
use crate::time::{Hour, Period};

/// The parts of the day of the Lden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Day,
    Evening,
    Night,
}

pub struct Zone {
    pub name: String,
    zone: TimeZone,
}

impl Zone {
    /// The zone of a place. Refuses one whose hours are not those of UTC, as in India: an hour would be of two parts.
    pub fn of(at: LatLon, period: Period) -> Result<Self> {
        let finder = tzf_rs::DefaultFinder::new();
        Self::named(finder.get_tz_name(at.lon, at.lat), period)
    }

    fn named(name: &str, period: Period) -> Result<Self> {
        let zone = TimeZone::get(name).with_context(|| format!("the time zone `{name}`"))?;
        let found = Self {
            name: name.to_owned(),
            zone,
        };
        for hour in period.first.0..=period.last.0 {
            if found.offset(Hour(hour)) % 3600 != 0 {
                bail!(
                    "the local time of {name} is not a whole number of hours from UTC: not supported"
                );
            }
        }
        Ok(found)
    }

    /// In seconds, at the beginning of an hour.
    fn offset(&self, hour: Hour) -> i64 {
        // Beyond the years jiff knows, any offset would do.
        let at = Timestamp::from_second(hour.0 * 3600).unwrap_or_default();
        i64::from(self.zone.to_offset(at).seconds())
    }

    pub fn part(&self, hour: Hour) -> Part {
        match (hour.0 + self.offset(hour) / 3600).rem_euclid(24) {
            7..19 => Part::Day,
            19..23 => Part::Evening,
            _ => Part::Night,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn period(first: &str, last: &str) -> Period {
        Period {
            first: Hour::first(first).unwrap(),
            last: Hour::last(last).unwrap(),
        }
    }

    #[test]
    fn the_parts_of_the_day_follow_the_summer_time() {
        let munich = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let zone = Zone::of(munich, period("2026-01-01", "2026-07-01")).unwrap();
        assert_eq!(zone.name, "Europe/Berlin");
        let part = |hour| zone.part(Hour::first(hour).unwrap());
        // One hour ahead of UTC in winter, two in summer.
        assert_eq!(part("2026-01-01T05"), Part::Night);
        assert_eq!(part("2026-01-01T06"), Part::Day);
        assert_eq!(part("2026-07-01T04"), Part::Night);
        assert_eq!(part("2026-07-01T05"), Part::Day);
        assert_eq!(part("2026-07-01T16"), Part::Day);
        assert_eq!(part("2026-07-01T17"), Part::Evening);
        assert_eq!(part("2026-07-01T20"), Part::Evening);
        assert_eq!(part("2026-07-01T21"), Part::Night);
    }

    #[test]
    fn a_zone_of_half_hours_is_refused() {
        assert!(Zone::named("Asia/Kolkata", period("2026-07-01", "2026-07-01")).is_err());
    }
}
