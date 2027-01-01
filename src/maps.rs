//! The maps of the page: one for the period, one for each way the runways are used (`docs/METHOD.md`, section 9).

use std::collections::BTreeMap;

use rayon::prelude::*;

use crate::exposure::{Exposure, LEVELS};
use crate::movements::Flows;
use crate::time::Hour;
use crate::zone::Part;

/// The flows used by a smaller share of the hours, in percent, share one map.
const RARE: usize = 5;
/// The most sets of hours: those of the flows, then the other flows, the unknown ones and no flow.
pub const MOST_SETS: usize = 100 / RARE + 3;
/// The energies of the evening and of the night count this many times more in the Lden: 5 and 10 dB.
const WEIGHTS: [f64; 3] = [1.0, 3.162_277_660_168_379_5, 10.0];

/// Hours put together, by the flows they use.
#[derive(Debug, PartialEq)]
pub struct Set {
    pub name: String,
    pub hours: usize,
    /// Those of the night.
    pub nights: usize,
    /// Whether the page has a map of it: not of the hours whose flows are unknown, nor of those that use none.
    pub shown: bool,
}

/// How the hours are put together.
pub struct Sets {
    pub sets: Vec<Set>,
    /// The set of each hour.
    pub of: BTreeMap<Hour, usize>,
    /// The flows that share the map of the rare ones, and their hours.
    pub rare: Vec<(String, usize)>,
}

/// The values of a map, by cell: a level is in dB(A), 0 where nothing is heard.
pub struct Map {
    pub name: String,
    pub hours: usize,
    /// The hours of the night. Without any, no Lnight is known: it is not a number.
    pub nights: usize,
    pub lden: Vec<f64>,
    pub lnight: Vec<f64>,
    pub laeq: Vec<f64>,
    /// For each of the levels, the passes that reach it.
    pub passes: [Vec<u32>; LEVELS.len()],
}

/// The place, among the maps of the energies, of a set in a part of the day.
pub fn energy_map(set: usize, part: Part) -> usize {
    set * WEIGHTS.len() + part as usize
}

fn name(flows: &[u16]) -> String {
    let names: Vec<String> = flows.iter().map(|d| format!("{d:03}°")).collect();
    let word = if flows.len() == 1 { "Flow" } else { "Flows" };
    format!("{word} {}", names.join(" + "))
}

impl Sets {
    /// Puts together the hours of the map: the flows used most come first.
    pub fn of(
        hours: impl Iterator<Item = Hour>,
        flows: &Flows,
        is_night: impl Fn(Hour) -> bool,
    ) -> Self {
        let mut by_flows: BTreeMap<&[u16], Vec<Hour>> = BTreeMap::new();
        let (mut none, mut unknown, mut rare_hours) = (Vec::new(), Vec::new(), Vec::new());
        let mut total = 0;
        for hour in hours {
            total += 1;
            match flows.hours.get(&hour) {
                None => unknown.push(hour),
                Some(used) if used.is_empty() => none.push(hour),
                Some(used) => by_flows.entry(used).or_default().push(hour),
            }
        }
        let mut by_flows: Vec<_> = by_flows.into_iter().collect();
        by_flows.sort_by_key(|(_, hours)| std::cmp::Reverse(hours.len()));
        let mut found = Self {
            sets: Vec::new(),
            of: BTreeMap::new(),
            rare: Vec::new(),
        };
        for (flows, hours) in by_flows {
            if hours.len() * 100 < RARE * total {
                found.rare.push((name(flows), hours.len()));
                rare_hours.extend(hours);
            } else {
                found.add(name(flows), hours, true);
            }
        }
        found.add("Other flows".to_owned(), rare_hours, true);
        found.add("Unknown: too few movements".to_owned(), unknown, false);
        found.add("No flow".to_owned(), none, false);
        for (hour, set) in &found.of {
            found.sets[*set].nights += usize::from(is_night(*hour));
        }
        found
    }

    fn add(&mut self, name: String, hours: Vec<Hour>, shown: bool) {
        if hours.is_empty() {
            return;
        }
        self.of
            .extend(hours.iter().map(|hour| (*hour, self.sets.len())));
        self.sets.push(Set {
            name,
            hours: hours.len(),
            nights: 0,
            shown,
        });
    }

    /// The map of the period, then those of the sets shown.
    pub fn maps(&self, exposure: &Exposure, cells: usize) -> Vec<Map> {
        let all: Vec<usize> = (0..self.sets.len()).collect();
        let mut maps = vec![self.map("The whole period", &all, exposure, cells)];
        for (i, set) in self.sets.iter().enumerate().filter(|(_, set)| set.shown) {
            maps.push(self.map(&set.name, &[i], exposure, cells));
        }
        maps
    }

    fn map(&self, name: &str, sets: &[usize], exposure: &Exposure, cells: usize) -> Map {
        let hours: usize = sets.iter().map(|set| self.sets[*set].hours).sum();
        let nights: usize = sets.iter().map(|set| self.sets[*set].nights).sum();
        let passes = |level: usize| {
            let of = |cell| {
                sets.iter()
                    .map(|set| exposure.passes(*set, cell, level))
                    .sum()
            };
            (0..cells).into_par_iter().map(of).collect()
        };
        let levels = |weights, hours| {
            let cells = (0..cells).into_par_iter();
            let energies = |cell: usize| {
                let parts = [Part::Day, Part::Evening, Part::Night];
                let of = move |set: &usize| {
                    parts.map(|part| exposure.energy(energy_map(*set, part), cell))
                };
                sets.iter().map(of)
            };
            cells
                .map(|cell| level(energies(cell), weights, hours))
                .collect()
        };
        Map {
            name: name.to_owned(),
            hours,
            nights,
            lden: levels(WEIGHTS, hours),
            lnight: levels([0.0, 0.0, 1.0], nights),
            laeq: levels([1.0; 3], hours),
            passes: std::array::from_fn(passes),
        }
    }
}

/// The mean level over some hours, from the energies of each set by part of the day; not a number without any hour.
fn level(energies: impl Iterator<Item = [f64; 3]>, weights: [f64; 3], hours: usize) -> f64 {
    if hours == 0 {
        return f64::NAN;
    }
    let mut energy = 0.0;
    for (of_part, weight) in energies.flat_map(|parts| parts.into_iter().zip(weights)) {
        energy += weight * of_part;
    }
    // Quieter than 0 dB(A) on average is nothing heard.
    (10.0 * libm::log10(energy / (hours as f64 * 3600.0))).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_night_is_told_over_its_own_hours() {
        // Two sets of hours, with 60 dB(A) during an hour of the day, and 50 during an hour of the night.
        let energies = [[3.6e9, 0.0, 0.0], [0.0, 0.0, 3.6e8]];
        let told = |weights, hours| level(energies.into_iter(), weights, hours);
        let night = [0.0, 0.0, 1.0];
        assert!((told(night, 1) - 50.0).abs() < 1e-9);
        assert!((told(night, 10) - 40.0).abs() < 1e-9);
        // In the Lden, the hour of the night counts as much as that of the day.
        assert!((told(WEIGHTS, 2) - 60.0).abs() < 1e-9);
        assert!(told(night, 0).is_nan());
        assert_eq!(told([0.0, 1.0, 0.0], 5), 0.0);
    }

    #[test]
    fn the_hours_are_put_together_by_their_flows() {
        let mut flows = Flows {
            directions: vec![83, 263],
            hours: BTreeMap::new(),
        };
        // 100 hours: 60 of a flow, 30 of the other, 4 of both, 5 of none, 1 unknown.
        for hour in 0..99 {
            let used = match hour {
                0..60 => vec![263],
                60..90 => vec![83],
                90..94 => vec![83, 263],
                _ => vec![],
            };
            flows.hours.insert(Hour(hour), used);
        }
        let sets = Sets::of((0..100).map(Hour), &flows, |hour| hour.0 % 10 == 0);
        let names: Vec<_> = sets
            .sets
            .iter()
            .map(|s| (&s.name[..], s.hours, s.shown))
            .collect();
        assert_eq!(
            names,
            [
                ("Flow 263°", 60, true),
                ("Flow 083°", 30, true),
                ("Other flows", 4, true),
                ("Unknown: too few movements", 1, false),
                ("No flow", 5, false),
            ]
        );
        assert_eq!(sets.rare, [("Flows 083° + 263°".to_owned(), 4)]);
        assert_eq!(
            [0, 60, 90, 94, 99].map(|h| sets.of[&Hour(h)]),
            [0, 1, 2, 4, 3]
        );
        assert_eq!(sets.of.len(), 100);
        assert_eq!(
            sets.sets.iter().map(|s| s.nights).collect::<Vec<_>>(),
            [6, 3, 1, 0, 0]
        );
    }

    #[test]
    fn a_flow_of_just_the_share_has_its_own_map() {
        // 100 hours of 20 flows, each used 5 % of the time: the most there can be.
        let of = |hour: i64| (Hour(hour), vec![(hour / 5) as u16 * 18]);
        let flows = Flows {
            directions: (0..20).map(|i| i * 18).collect(),
            hours: (0..100).map(of).collect(),
        };
        let sets = Sets::of((0..100).map(Hour), &flows, |_| false);
        assert_eq!((sets.sets.len(), sets.rare.len()), (20, 0));
        assert!(sets.sets.len() <= MOST_SETS);
    }

    #[test]
    fn each_part_of_the_day_of_each_set_has_its_place() {
        let parts = [Part::Day, Part::Evening, Part::Night];
        let places = (0..3).flat_map(|set| parts.map(|part| energy_map(set, part)));
        assert_eq!(places.collect::<Vec<_>>(), (0..9).collect::<Vec<_>>());
    }
}
