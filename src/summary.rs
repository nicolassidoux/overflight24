//! The summary: what was computed, its figures, its limits and its credits, for the page.

use std::fmt::Write;

use rayon::prelude::*;

use crate::exposure::LEVELS;
use crate::grid::Grid;
use crate::maps::Map;
use crate::reception::Reception;
use crate::types::Tables;

/// The contours of the page: the Lden and the Lnight in dB (the guideline of the WHO, then the maps of
/// Directive 2002/49/EC), and the passes a day (chosen by us).
pub const LDEN_CONTOURS: [f64; 2] = [45.0, 55.0];
pub const LNIGHT_CONTOURS: [f64; 2] = [40.0, 50.0];
pub const PASS_CONTOURS: [f64; 4] = [5.0, 20.0, 50.0, 100.0];

/// What the reader must know of the levels, and which way it moves them.
const LIMITS: [[&str; 2]; 15] = [
    [
        "These values are estimates, computed by a method different from that of the official noise maps, and have no regulatory validity",
        "",
    ],
    [
        "Where the receivers hear little, the map reads as quiet. The map of the reception tells where, as far as the aircraft received can tell it: one never received, or lost in altitude for good, is not seen missing",
        "too low where the reception is poor, and maybe where it is not known",
    ],
    [
        "An hour partly received counts whole",
        "too low where the receivers were down",
    ],
    [
        "Helicopters, gliders, most military aircraft and the other types without noise data are left out, as are the aircraft whose type is not known",
        "too low, most of all near small airfields",
    ],
    [
        "The types of the aircraft come from two registers, neither always up to date",
        "either way: an aircraft is left out, or of a wrong type",
    ],
    [
        "The thrust is not observed: it is inferred from the path, with a weight and flaps taken from rules",
        "either way, by 1 to 2 dB in a climb",
    ],
    [
        "The reverse thrust after a landing is computed as a forward thrust",
        "too low beside a runway",
    ],
    [
        "The ground is taken as soft everywhere",
        "too low beside a track over water or hard ground",
    ],
    [
        "No screening by the relief, no refraction by the wind and the temperature",
        "either way behind a hill, downwind and upwind",
    ],
    [
        "The weather is that of one station at a time, near the ground",
        "either way far from it, and aloft",
    ],
    [
        "A gap in the reception leaves a hole in a path; near the ground, the end of a flight not received is missing, or estimated, at times beside the runway",
        "too low near the hole or the runway, too high where the end is misplaced",
    ],
    [
        "Positions that jump may be kept, and good ones left out",
        "either way along a path",
    ],
    [
        "Only the aircraft within 30 km of the map and up to 10 000 m above the ground are counted",
        "slightly too low",
    ],
    [
        "An aircraft that comes back before its level has fallen by 10 dB makes one pass",
        "too few passes under a circuit",
    ],
    [
        "The flows are found from the take-offs and the landings received: runways a few degrees apart make one, and an early turn may make one of its own",
        "the maps by flow",
    ],
];

/// What the levels follow, for the reader to know when it is Doc 29. The page links to this table.
const METHOD: &str = "The method, and the noise tables";
/// The official tables, then the calibrated ones.
const TABLES: [[&str; 2]; 2] = [
    [
        "Official",
        "The method of ECAC Doc 29, 5th edition, with the noise tables (ANP) of Directive (EU) 2015/996, applied to the tracks observed and to the weather of each hour. It follows it at best: the thrust is inferred from the path, and the project chose where Doc 29 says nothing, or where it could be more precise. The slope of the runways, the reverse thrust, the screening by the relief and the refraction are not computed",
    ],
    [
        "Calibrated",
        "The same computation, outside Doc 29: a value in dB is added to the levels of each aircraft, one for the departures and one for the approaches, some 3 dB for most jets. It is what the official tables lack, in the median, against the noise stations of Paris, Minneapolis and Tokyo-Haneda. The jets not measured take the median of the others; the propeller aircraft, none of them measured, keep their official levels",
    ],
];

/// How far the levels are from those of noise stations, by the official tables then by the calibrated ones.
const AGAINST_STATIONS: [[&str; 2]; 2] = [
    [
        "By the official tables: pass by pass, the levels are below those of the noise stations of six airports, by some 1.3 to 4.8 dB by airport and phase of flight",
        "too low; each dB is some 20 % of the area of a contour",
    ],
    [
        "By the calibrated tables: pass by pass, the levels are from 1.8 dB below those of the same stations to 1.8 dB above, by airport and phase of flight; for one type of aircraft, up to some 3 dB away",
        "either way, rather too high for the approaches near a runway; each dB is some 20 % of the area of a contour",
    ],
];

/// What the fast computation adds.
const FAST: [&str; 2] = [
    "Fast computation, outside Doc 29: far from an aircraft, its sound was computed at points up to 2 km apart, and estimated between them",
    "either way, by under 0.2 dB over 35 dB and by up to some 0.6 dB on the quietest cells; the passes counted, by under 0.5 % in all, by up to some ten a day on a few cells",
];

const CREDITS: [[&str; 2]; 9] = [
    [
        "Measures of the noise stations, which the limits and the calibration rest on",
        "Source: Bruitparif, for Paris; the Metropolitan Airports Commission, for Minneapolis; the airport of Chicago-O'Hare; the Ministry of Land, Infrastructure, Transport and Tourism of Japan, for Tokyo-Haneda; Data: Lisbon Finals (lisbonfinals.com), under CC BY 4.0; adjusted by the project",
    ],
    [
        "Positions and types",
        "adsb.lol (https://adsb.lol), under the Open Database License 1.0 (https://opendatacommons.org/licenses/odbl/1-0/)",
    ],
    [
        "Noise and performance of the aircraft",
        "ANP data of Directive (EU) 2015/996, Annex II, Appendix I, as amended by Delegated Directive (EU) 2021/1226 (Official Journal of the European Union, L 168, 1.7.2015, and L 269, 28.7.2021), extracted by the project",
    ],
    [
        "Aircraft that stands for another",
        "the ANP substitution table of EASA; for the types it lacks, a table of the project made from the certified noise levels of EASA (https://www.easa.europa.eu)",
    ],
    [
        "Terrain",
        "produced using Copernicus WorldDEM-30 © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30",
    ],
    [
        "Weather",
        "Global Historical Climatology Network hourly (GHCNh), version 1.1.0, NOAA National Centers for Environmental Information",
    ],
    [
        "Aircraft register",
        "the aircraft database of The OpenSky Network (https://opensky-network.org), and the types in the traces of adsb.lol",
    ],
    ["Airports", "OurAirports (https://ourairports.com)"],
    [
        "Base map",
        "© OpenStreetMap contributors (https://www.openstreetmap.org/copyright); tiles of OSM France, OSM Germany or OSM Switzerland",
    ],
];

/// Titled tables, whose first row is a heading.
pub struct Summary {
    title: String,
    tables: Vec<(&'static str, Vec<Vec<String>>)>,
}

/// The noise tables, in the words of the page.
pub fn name(tables: Tables) -> &'static str {
    match tables {
        Tables::Official => "Official",
        Tables::Calibrated => "Calibrated",
    }
}

pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.map(str::to_owned).to_vec()
}

impl Summary {
    pub fn new(title: String) -> Self {
        Self {
            title,
            tables: Vec::new(),
        }
    }

    pub fn add<const N: usize>(
        &mut self,
        title: &'static str,
        heading: [&str; N],
        rows: impl IntoIterator<Item = [String; N]>,
    ) {
        let mut table = vec![row(heading)];
        table.extend(rows.into_iter().map(Vec::from));
        self.tables.push((title, table));
    }

    /// The surfaces and the extremes of each map, by the noise tables.
    pub fn add_figures(&mut self, grid: &Grid, tables: &[Tables], maps: &[Vec<Map>]) {
        let cells: Vec<usize> = (0..grid.len())
            .into_par_iter()
            .filter(|cell| grid.holds(*cell))
            .collect();
        let km2 = grid.side * grid.side / 1e6;
        let surface = |is_in: &(dyn Fn(usize) -> bool + Sync)| {
            let count = cells.par_iter().filter(|cell| is_in(**cell)).count();
            format!("{:.*} km²", usize::from(km2 < 1.0), count as f64 * km2)
        };
        let highest = |values: &(dyn Fn(usize) -> f64 + Sync)| {
            let highest = cells.par_iter().map(|cell| values(*cell));
            let highest = highest.reduce(|| 0.0, f64::max);
            format!("{highest:.1}")
        };
        for (i, first) in maps[0].iter().enumerate() {
            let mut heading = vec![first.name.clone()];
            heading.extend(tables.iter().map(|tables| name(*tables).to_owned()));
            let mut rows = vec![heading];
            let mut add = |what: String, value: &dyn Fn(&Map) -> String| {
                let values = maps.iter().map(|maps| value(&maps[i]));
                rows.push(std::iter::once(what).chain(values).collect());
            };
            for contour in LDEN_CONTOURS {
                add(format!("Lden of {contour} dB or more"), &|map| {
                    surface(&|cell| map.lden[cell] >= contour)
                });
            }
            for contour in LNIGHT_CONTOURS {
                add(format!("Lnight of {contour} dB or more"), &|map| {
                    if map.nights == 0 {
                        return "no hour of the night".to_owned();
                    }
                    surface(&|cell| map.lnight[cell] >= contour)
                });
            }
            add("Highest Lden, highest LAeq".to_owned(), &|map| {
                format!(
                    "{} dB, {} dB",
                    highest(&|cell| map.lden[cell]),
                    highest(&|cell| map.laeq[cell])
                )
            });
            for (i, level) in LEVELS.iter().enumerate() {
                let a_day = |map: &Map, cell: usize| {
                    24.0 * f64::from(map.passes[i][cell]) / map.hours as f64
                };
                for contour in PASS_CONTOURS {
                    let what = format!("{contour} passes a day or more at {level} dB(A) or more");
                    add(what, &|map| surface(&|cell| a_day(map, cell) >= contour));
                }
                add(
                    format!("Most passes a day at {level} dB(A) or more"),
                    &|map| highest(&|cell| a_day(map, cell)),
                );
            }
            let title = if i == 0 {
                "The figures of the whole period"
            } else {
                "The figures of a flow"
            };
            self.tables.push((title, rows));
        }
    }

    /// The share of the map by reception.
    pub fn add_reception(&mut self, grid: &Grid, reception: &[Reception]) {
        let cells: Vec<usize> = (0..grid.len()).filter(|cell| grid.holds(*cell)).collect();
        let named = [
            (Reception::Good, "Good, down to near the ground"),
            (
                Reception::Fair,
                "Fair: 30 % or more of the take-offs and landings around are lost before the ground",
            ),
            (Reception::Poor, "Poor: half of them or more are"),
            (
                Reception::PoorAloft,
                "Poor even in altitude: half of the flights or more are lost there for over 2 min",
            ),
            (
                Reception::Unknown,
                "Not known: under 5 flights around, near the ground",
            ),
        ];
        let rows = named.map(|(of, name)| {
            let count = cells.iter().filter(|cell| reception[**cell] == of).count();
            let share = 100.0 * count as f64 / cells.len().max(1) as f64;
            [name.to_owned(), format!("{share:.0} %")]
        });
        self.add(
            "The reception, over the whole period",
            [
                "Reception within 10 km, over the map only",
                "Share of the map",
            ],
            rows,
        );
    }

    pub fn add_limits_and_credits(&mut self, tables: &[Tables], fast: bool) {
        let owned = |[a, b]: [&str; 2]| [a.to_owned(), b.to_owned()];
        let mut limits = LIMITS.to_vec();
        limits.splice(
            1..1,
            tables
                .iter()
                .map(|tables| AGAINST_STATIONS[*tables as usize]),
        );
        if fast {
            limits.insert(1, FAST);
        }
        // Both, whatever is shown: the reader learns what the others would be.
        self.add(
            METHOD,
            ["Noise tables", "What the maps are"],
            TABLES.map(owned),
        );
        let limits = limits.into_iter().map(owned);
        self.add("The limits", ["Limit", "Effect"], limits);
        self.add("The credits", ["What", "Source"], CREDITS.map(owned));
    }

    pub fn html(&self) -> String {
        let mut text = format!("<h1>{}</h1>\n", escaped(&self.title));
        for (title, rows) in &self.tables {
            let id = if *title == METHOD {
                " id=\"levels\""
            } else {
                ""
            };
            let _ = writeln!(text, "<h2{id}>{title}</h2>\n<table>");
            for (i, row) in rows.iter().enumerate() {
                let tag = if i == 0 { "th" } else { "td" };
                text += "<tr>";
                for cell in row {
                    let _ = write!(text, "<{tag}>{}</{tag}>", escaped(cell));
                }
                text += "</tr>\n";
            }
            text += "</table>\n";
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_written() {
        let mut summary = Summary::new("A & B".to_owned());
        summary.add(
            "The table",
            ["x", "y"],
            [["1 | 2".to_owned(), "<3".to_owned()]],
        );
        assert_eq!(
            summary.html(),
            "<h1>A &amp; B</h1>\n<h2>The table</h2>\n<table>\n<tr><th>x</th><th>y</th></tr>\n<tr><td>1 | 2</td><td>&lt;3</td></tr>\n</table>\n"
        );
    }

    /// The rows of the table of this title.
    fn rows<'a>(summary: &'a Summary, title: &str) -> &'a [Vec<String>] {
        let found = summary.tables.iter().find(|table| table.0 == title);
        &found.unwrap().1
    }

    #[test]
    fn the_figures_are_the_surfaces_and_the_extremes() {
        let at = crate::place::LatLon {
            lat: 48.0,
            lon: 9.0,
        };
        for (side, surfaces) in [(500, ["0.8 km²", "0.5 km²"]), (2_000, ["12 km²", "8 km²"])] {
            let grid = Grid::new(at, 10, side);
            let held: Vec<usize> = (0..grid.len()).filter(|cell| grid.holds(*cell)).collect();
            // Some cells have a value, and the corner, out of the map, a larger one that does not count.
            let values = |at: &[f64]| {
                let mut values = vec![0.0; grid.len()];
                values[0] = 99.0;
                for (cell, value) in held.iter().zip(at) {
                    values[*cell] = *value;
                }
                values
            };
            let passes = |at: &[f64]| values(at).iter().map(|x| *x as u32).collect::<Vec<u32>>();
            // Of 12 hours: the passes a day are twice as many.
            let map = |name: &str, nights: usize, more: f64| Map {
                name: name.to_owned(),
                hours: 12,
                nights,
                lden: values(&[45.0, 55.0, 60.0 + more]),
                lnight: values(&[39.9, 40.0, 50.0]),
                laeq: values(&[58.0 + more]),
                passes: std::array::from_fn(|i| {
                    if i == 1 {
                        passes(&[2.0, 3.0, 25.0])
                    } else {
                        passes(&[])
                    }
                }),
            };
            let mut summary = Summary::new(String::new());
            let maps = [
                vec![map("All", 3, 0.0), map("Flow 080°", 0, 0.0)],
                vec![map("All", 3, 2.0), map("Flow 080°", 0, 2.0)],
            ];
            summary.add_figures(&grid, &[Tables::Official, Tables::Calibrated], &maps);
            let titles: Vec<&str> = summary.tables.iter().map(|table| table.0).collect();
            assert_eq!(
                titles,
                ["The figures of the whole period", "The figures of a flow"]
            );
            let [three, two] = surfaces;
            let one = if side == 500 { "0.2 km²" } else { "4 km²" };
            let none = if side == 500 { "0.0 km²" } else { "0 km²" };
            let found = rows(&summary, titles[0]);
            assert_eq!(found[0], ["All", "Official", "Calibrated"]);
            assert_eq!(found[1], ["Lden of 45 dB or more", three, three]);
            assert_eq!(found[2], ["Lden of 55 dB or more", two, two]);
            assert_eq!(found[3], ["Lnight of 40 dB or more", two, two]);
            assert_eq!(found[4], ["Lnight of 50 dB or more", one, one]);
            assert_eq!(
                found[5],
                [
                    "Highest Lden, highest LAeq",
                    "60.0 dB, 58.0 dB",
                    "62.0 dB, 60.0 dB"
                ]
            );
            assert_eq!(
                found[6][..2],
                ["5 passes a day or more at 50 dB(A) or more", none]
            );
            assert_eq!(
                found[11][..2],
                ["5 passes a day or more at 55 dB(A) or more", two]
            );
            assert_eq!(
                found[12][..2],
                ["20 passes a day or more at 55 dB(A) or more", one]
            );
            assert_eq!(
                found[14][..2],
                ["100 passes a day or more at 55 dB(A) or more", none]
            );
            assert_eq!(
                found[15][..2],
                ["Most passes a day at 55 dB(A) or more", "50.0"]
            );
            assert_eq!(found.len(), 31);
            let flow = rows(&summary, titles[1]);
            assert_eq!(flow[0][0], "Flow 080°");
            assert_eq!(flow[3][1], "no hour of the night");
        }
    }

    #[test]
    fn the_reception_is_told_by_share_of_the_map() {
        let at = crate::place::LatLon {
            lat: 48.0,
            lon: 9.0,
        };
        let grid = Grid::new(at, 10, 1_000);
        let held: Vec<usize> = (0..grid.len()).filter(|cell| grid.holds(*cell)).collect();
        // A quarter is good, a tenth poor, the rest not known; what is out of the map does not count.
        let mut reception = vec![Reception::Fair; grid.len()];
        for (i, cell) in held.iter().enumerate() {
            reception[*cell] = match i * 100 / held.len() {
                ..25 => Reception::Good,
                25..35 => Reception::Poor,
                _ => Reception::Unknown,
            };
        }
        let mut summary = Summary::new(String::new());
        summary.add_reception(&grid, &reception);
        let shares: Vec<&str> = summary.tables[0]
            .1
            .iter()
            .map(|row| row[1].as_str())
            .collect();
        assert_eq!(
            shares,
            ["Share of the map", "25 %", "0 %", "10 %", "0 %", "65 %"]
        );
    }

    #[test]
    fn the_limits_are_those_of_what_is_shown() {
        let limits = |tables: &[Tables], fast: bool| {
            let mut summary = Summary::new(String::new());
            summary.add_limits_and_credits(tables, fast);
            assert!(
                summary
                    .html()
                    .contains("<h2 id=\"levels\">The method, and the noise tables</h2>")
            );
            assert!(summary.html().contains("<h2>The credits</h2>"));
            assert_eq!(rows(&summary, METHOD)[1][0], name(Tables::Official));
            assert_eq!(rows(&summary, METHOD)[2][0], name(Tables::Calibrated));
            assert_eq!(rows(&summary, "The credits").len(), 1 + CREDITS.len());
            let limits = rows(&summary, "The limits").iter();
            limits.map(|row| row[0].clone()).collect::<Vec<_>>()
        };
        let [official, calibrated] = AGAINST_STATIONS.map(|[limit, _]| limit);
        let both = limits(&[Tables::Official, Tables::Calibrated], true);
        assert_eq!(
            both[1..6],
            [LIMITS[0][0], FAST[0], official, calibrated, LIMITS[1][0]]
        );
        let one = limits(&[Tables::Calibrated], false);
        assert_eq!(one[1..4], [LIMITS[0][0], calibrated, LIMITS[1][0]]);
        assert_eq!(one.len(), 2 + LIMITS.len());
    }
}
