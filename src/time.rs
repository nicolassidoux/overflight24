//! Hours and days, in UTC.

use std::fmt;

use jiff::civil::Date;

/// An hour, counted from 1970-01-01T00Z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hour(pub i64);

/// A day, counted from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i64);

/// The hours from `first` to `last`, both included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub first: Hour,
    pub last: Hour,
}

const EPOCH: Date = Date::constant(1970, 1, 1);

impl Hour {
    /// The first hour a text names: a day begins at 00.
    pub fn first(text: &str) -> Result<Self, String> {
        Self::parse(text, 0)
    }

    /// The last hour a text names: a day ends at 23.
    pub fn last(text: &str) -> Result<Self, String> {
        Self::parse(text, 23)
    }

    fn parse(text: &str, hour_of_a_day: i64) -> Result<Self, String> {
        let (day, hour) = match text.split_once('T') {
            None => (text, Some(hour_of_a_day)),
            Some((day, hour)) if hour.len() == 2 => {
                (day, hour.parse().ok().filter(|h| (0..24).contains(h)))
            }
            Some((day, _)) => (day, None),
        };
        match (Day::parse(day), hour) {
            (Some(day), Some(hour)) => Ok(Self(day.0 * 24 + hour)),
            _ => Err("expected a day (2026-07-01) or an hour (2026-07-01T06)".to_owned()),
        }
    }

    /// The hour of an instant, in milliseconds since 1970.
    pub fn of(ms: i64) -> Self {
        Self(ms.div_euclid(3_600_000))
    }

    pub fn day(self) -> Day {
        Day(self.0.div_euclid(24))
    }
}

impl Day {
    pub fn parse(text: &str) -> Option<Self> {
        let date: Date = (text.len() == 10).then(|| text.parse().ok())??;
        Some(Self(i64::from((date - EPOCH).get_days())))
    }

    pub fn today() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Self(now.map_or(0, |since| (since.as_secs() / 86_400) as i64))
    }

    pub fn date(self) -> Date {
        EPOCH.saturating_add(jiff::Span::new().days(self.0))
    }

    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl Period {
    /// The days it touches.
    pub fn days(self) -> impl Iterator<Item = Day> {
        (self.first.day().0..=self.last.day().0).map(Day)
    }

    pub fn hours(self) -> i64 {
        self.last.0 - self.first.0 + 1
    }
}

impl fmt::Display for Hour {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}T{:02}", self.day(), self.0.rem_euclid(24))
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.date())
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{} to {} UTC, {} hours",
            self.first,
            self.last,
            self.hours()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_its_first_or_its_last_hour() {
        let (first, last) = (
            Hour::first("2026-07-01").unwrap(),
            Hour::last("2026-07-31").unwrap(),
        );
        let july = Period { first, last };
        assert_eq!(
            july.to_string(),
            "2026-07-01T00 to 2026-07-31T23 UTC, 744 hours"
        );
        assert_eq!(july.days().count(), 31);
        assert_eq!(Hour::first("1970-01-02T03"), Ok(Hour(27)));
        assert_eq!(Hour::last("1970-01-02T03"), Ok(Hour(27)));
    }

    #[test]
    fn today_is_the_day_of_the_clock_and_comes_before_the_next() {
        let day = || Day(jiff::Timestamp::now().as_second().div_euclid(86_400));
        let (before, today, after) = (day(), Day::today(), day());
        assert!((before..=after).contains(&today), "{today}");
        assert_eq!(Day(3).next(), Day(4));
    }

    #[test]
    fn a_wrong_hour_is_refused() {
        for text in [
            "2026-7-1",
            "2026-02-30",
            "2026-07-01T24",
            "2026-07-01T6",
            "2026-07-01T06:00",
            "",
            "T06",
        ] {
            assert!(Hour::first(text).is_err(), "{text}");
        }
    }
}
