//! Which aircraft of the noise tables stands for each aircraft seen (`docs/METHOD.md`, section 6).
//!
//! Where each datum comes from; the README of each folder tells how it was made, and how to make it again:
//!
//! - **the type of an address**: the traces of adsb.lol, then the database of OpenSky; which one holds where they
//!   disagree is a rule of the project, drawn from a measure;
//! - **the noise of an aircraft**: published, the ANP tables of the directive (`reference/cnossos-eu-anp`);
//! - **the aircraft that stands for a type, and its correction**: published, the table of EASA
//!   (`reference/easa-substitutions`);
//! - **the same for the types that table lacks**: ours (`reference/own-substitutions`), which also replaces
//!   four of its entries, the aircraft chosen by hand, the correction computed from the certified levels of EASA;
//! - **the calibration**, for the calibrated maps alone: ours (`reference/noise-calibration`), from the measures of noise
//!   stations; how it was made is in `docs/calibration`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result};

use crate::anp::{Aircraft, Table, needed};
use crate::trace::packed;

/// Who says that an aircraft of the noise tables stands for a type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Origin {
    /// The table of EASA, or the type is that aircraft itself, not corrected.
    Published,
    /// The table of the project, by a correction up to `FAR_DB`.
    Project,
    /// The table of the project, by a correction over `FAR_DB`.
    ProjectFar,
}

/// Over it, a correction may be the sign of a poor proxy, in dB: a choice of the project (`docs/METHOD.md`, section 6),
/// that the summary names.
const FAR_DB: f64 = 5.0;

/// An aircraft of the noise tables with the corrections of its levels, in dB, for a departure and for an approach.
#[derive(Clone, Debug, PartialEq)]
pub struct Proxy {
    pub name: String,
    pub corrections: [f64; 2],
    pub origin: Origin,
}

/// Why an aircraft has none.
#[derive(Clone, Debug, PartialEq)]
pub enum Unknown {
    /// The address is in no register, or without a type.
    Type,
    /// No aircraft of the noise tables stands for this type.
    Proxy(String),
}

/// What the traces say of the type of an aircraft.
pub struct TypeOfTrace {
    pub designator: String,
    pub registration: Option<String>,
}

/// The register of the aircraft: a type designator and a model, by address.
pub struct Registry(BTreeMap<u32, (String, Option<String>)>);

fn is_designator(text: &str) -> bool {
    (2..=4).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

impl Registry {
    /// Brings together the aircraft database of OpenSky and the types the traces give; `sent` tells whether an
    /// address sent a callsign.
    pub fn read(
        path: &Path,
        of_traces: BTreeMap<u32, TypeOfTrace>,
        sent: impl Fn(u32, u64) -> bool,
    ) -> Result<Self> {
        Self::open(path, of_traces, sent).with_context(|| path.display().to_string())
    }

    fn open(
        path: &Path,
        of_traces: BTreeMap<u32, TypeOfTrace>,
        sent: impl Fn(u32, u64) -> bool,
    ) -> Result<Self> {
        let mut file = csv::ReaderBuilder::new()
            .quote(b'\'')
            .flexible(true)
            .from_reader(File::open(path)?);
        let header = file.byte_headers()?.clone();
        let column = |name: &str| {
            header
                .iter()
                .position(|h| h.trim_ascii() == name.as_bytes())
                .with_context(|| format!("no column {name}"))
        };
        let (address, designator) = (column("icao24")?, column("typecode")?);
        let (model, registration) = (column("model")?, column("registration")?);
        // Of two rows of an address, the last holds, whole.
        let mut of_file = BTreeMap::new();
        let mut row = csv::ByteRecord::new();
        while file.read_byte_record(&mut row)? {
            // A row of another width is damaged.
            if row.len() != header.len() {
                continue;
            }
            let cell = |i: usize| {
                std::str::from_utf8(&row[i])
                    .map(str::trim)
                    .ok()
                    .filter(|text| !text.is_empty())
            };
            let Some(address) = cell(address)
                .filter(|a| a.len() == 6)
                .and_then(|a| u32::from_str_radix(a, 16).ok())
            else {
                continue;
            };
            let designator = cell(designator)
                .filter(|text| is_designator(text))
                .map(str::to_owned);
            of_file.insert(
                address,
                designator.map(|designator| {
                    let text = |i| cell(i).map(str::to_owned);
                    (designator, text(model), text(registration))
                }),
            );
        }
        // The traces are the more recent: their type holds, unless the aircraft sends the registration of OpenSky and
        // they give another.
        let is_sent = |address, registration: &str| {
            [registration, &normal(registration)]
                .iter()
                .any(|text| !text.is_empty() && sent(address, packed(text)))
        };
        let mut all = BTreeMap::new();
        for (address, of_trace) in of_traces {
            if !is_designator(&of_trace.designator) {
                continue;
            }
            if let Some(Some((designator, _, Some(registration)))) = of_file.get(&address)
                && *designator != of_trace.designator
                && of_trace
                    .registration
                    .is_some_and(|other| normal(&other) != normal(registration))
                && is_sent(address, registration)
            {
                continue;
            }
            all.insert(address, (of_trace.designator, None));
        }
        for (address, entry) in of_file {
            let Some((designator, model, _)) = entry else {
                continue;
            };
            // Of the same type, OpenSky adds the model.
            if all.get(&address).is_none_or(|(d, _)| *d == designator) {
                all.insert(address, (designator, model));
            }
        }
        Ok(Self(all))
    }
}

/// A certified configuration of a type, and the aircraft of the noise tables that stands for it.
#[derive(Clone, Debug)]
struct Configuration {
    /// The variant, in capitals and digits.
    airframe: String,
    proxy: String,
    corrections: [f64; 2],
    origin: Origin,
}

/// The noise tables of the aircraft: those of the directive, or the same with the calibration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tables {
    Official,
    Calibrated,
}

/// What stands for each type designator.
pub struct Substitutions {
    of_types: BTreeMap<String, Vec<Configuration>>,
    /// What noise stations add to the levels of the aircraft of the noise tables, for the calibrated maps.
    calibration: BTreeMap<String, [f64; 2]>,
}

/// Its letters and digits, in capitals.
fn normal(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// What noise stations add to the levels of an aircraft of the noise tables, in dB, for a departure and for an approach.
fn calibration(aircraft: &BTreeMap<String, Aircraft>) -> BTreeMap<String, [f64; 2]> {
    let table = Table::read(include_str!(
        "../reference/noise-calibration/calibration.csv"
    ));
    let read = table.0.iter().map(|row| {
        assert!(aircraft.contains_key(&row[0]), "{} is not known", &row[0]);
        (row[0].to_owned(), [needed(&row[1]), needed(&row[2])])
    });
    read.collect()
}

impl Substitutions {
    /// Reads the tables of EASA (`reference/easa-substitutions`), that of the project
    /// (`reference/own-substitutions`), and the calibration (`reference/noise-calibration`).
    pub fn read(aircraft: &BTreeMap<String, Aircraft>) -> Self {
        let mut read = Self::of(
            include_str!("../reference/easa-substitutions/by_code.csv"),
            include_str!("../reference/easa-substitutions/by_configuration.csv"),
            include_str!("../reference/own-substitutions/by_code.csv"),
            aircraft,
        );
        read.calibration = calibration(aircraft);
        read
    }

    fn of(
        by_code: &str,
        by_configuration: &str,
        own: &str,
        aircraft: &BTreeMap<String, Aircraft>,
    ) -> Self {
        let pairs: BTreeSet<(String, String)> = Table::read(by_code)
            .0
            .iter()
            .filter(|row| aircraft.contains_key(&row[1]))
            .map(|row| (row[0].to_owned(), row[1].to_owned()))
            .collect();
        let mut configurations: BTreeMap<String, Vec<Configuration>> = pairs
            .iter()
            .map(|(code, _)| (code.clone(), Vec::new()))
            .collect();
        for row in &Table::read(by_configuration).0 {
            let pair = (row[0].to_owned(), row[2].to_owned());
            if pairs.contains(&pair) {
                let (code, proxy) = pair;
                configurations.entry(code).or_default().push(Configuration {
                    airframe: normal(&row[1]),
                    proxy,
                    corrections: [needed(&row[3]), needed(&row[4])],
                    origin: Origin::Published,
                });
            }
        }
        for (code, rows) in &configurations {
            assert!(!rows.is_empty(), "the type {code} has no configuration");
        }
        // The table of the project goes before that of EASA.
        for row in &Table::read(own).0 {
            let proxy = row[1].to_owned();
            assert!(aircraft.contains_key(&proxy), "{proxy} is not known");
            let corrections = [needed(&row[2]), needed(&row[3])];
            let origin = if &row[4] == "0" {
                // It rests on no certified variant: the type is that aircraft itself.
                Origin::Published
            } else if corrections.iter().any(|c| c.abs() > FAR_DB) {
                Origin::ProjectFar
            } else {
                Origin::Project
            };
            let configuration = Configuration {
                airframe: String::new(),
                proxy,
                corrections,
                origin,
            };
            configurations.insert(row[0].to_owned(), vec![configuration]);
        }
        Self {
            of_types: configurations,
            calibration: BTreeMap::new(),
        }
    }

    /// The corrections of a proxy; with the calibration, what noise stations add to them, if they measured such an aircraft.
    pub fn corrections(&self, proxy: &Proxy, tables: Tables) -> [f64; 2] {
        let measured = match tables {
            Tables::Official => None,
            Tables::Calibrated => self.calibration.get(&proxy.name),
        };
        let more = measured.unwrap_or(&[0.0; 2]);
        std::array::from_fn(|phase| proxy.corrections[phase] + more[phase])
    }

    /// The aircraft that stands for an address, with its corrections before the calibration.
    pub fn proxy(
        &self,
        registry: &Registry,
        address: u32,
        aircraft: &BTreeMap<String, Aircraft>,
    ) -> Result<Proxy, Unknown> {
        let (designator, model) = registry.0.get(&address).ok_or(Unknown::Type)?;
        let Some(all) = self.of_types.get(designator) else {
            let itself = || Proxy {
                name: designator.clone(),
                corrections: [0.0; 2],
                origin: Origin::Published,
            };
            return aircraft
                .contains_key(designator)
                .then(itself)
                .ok_or_else(|| Unknown::Proxy(designator.clone()));
        };
        // The longest variant named in the model, if one alone is the longest.
        let model = normal(model.as_deref().unwrap_or_default());
        let variants: BTreeSet<&str> = all.iter().map(|c| &c.airframe[..]).collect();
        let named: Vec<&str> = variants
            .into_iter()
            .filter(|v| !v.is_empty() && model.contains(v))
            .collect();
        let longest = named.iter().map(|v| v.len()).max();
        let longest: Vec<&str> = named
            .into_iter()
            .filter(|v| Some(v.len()) == longest)
            .collect();
        let own = |c: &&Configuration| longest.len() != 1 || c.airframe == longest[0];
        let mut by_proxy: BTreeMap<&str, Vec<[f64; 2]>> = BTreeMap::new();
        for configuration in all.iter().filter(own) {
            by_proxy
                .entry(&configuration.proxy)
                .or_default()
                .push(configuration.corrections);
        }
        // The mean of its corrections; of several, the quietest.
        let mean = |corrections: &[[f64; 2]], i: usize| {
            let mut values: Vec<f64> = corrections.iter().map(|c| c[i]).collect();
            values.sort_by(f64::total_cmp);
            values.iter().sum::<f64>() / values.len() as f64
        };
        let proxies = by_proxy.into_iter().map(|(name, corrections)| {
            let corrections = [mean(&corrections, 0), mean(&corrections, 1)];
            let [departure, approach] = aircraft[name].loudness();
            let loudness = (departure + corrections[0], approach + corrections[1]);
            (
                loudness,
                Proxy {
                    name: name.to_owned(),
                    corrections,
                    // The configurations of a type come from one table.
                    origin: all[0].origin,
                },
            )
        });
        let quietest =
            proxies.min_by(|(a, _), (b, _)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        quietest
            .map(|(_, proxy)| proxy)
            .ok_or_else(|| Unknown::Proxy(designator.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anp;

    #[test]
    fn the_type_is_that_of_the_traces_unless_the_aircraft_sends_another_registration() {
        let file = "'icao24','model','registration','typecode'\n\
            '000001','A320 214','OE-IHA','A320'\n\
            '000002','H125','OM-DOM','AS50'\n\
            '000003','182T','N10100','C82T'\n\
            '000004','A320 214','D-AAAA','A320'\n\
            '000005','A320 214','D-AAAB','A320'\n\
            '000006','A320 214','D-AAAC','A320'\n\
            '000007','A320 214','D-AAAD',''\n\
            '000009','A320 214','','A320'\n\
            '000010','A320 214','??','A320'\n\
            '000011','H125','OO-SNL','AS50'\n";
        let path = std::env::temp_dir().join(format!("overflight-registry-{}", std::process::id()));
        std::fs::write(&path, file).unwrap();
        let of_traces = [
            (1, "G2CA", Some("OE-XNC")),
            (2, "L410", Some("OM-JUM")),
            (3, "GLF6", Some("N10100")),
            (4, "A320", Some("D-ABCD")),
            (6, "not one", None),
            (7, "A20N", None),
            (8, "B738", None),
            (9, "A20N", Some("D-AAAE")),
            (16, "A20N", Some("D-AAAF")),
            (17, "A20N", Some("D-AAAG")),
        ];
        let of_traces = of_traces.map(|(address, designator, registration)| {
            let (designator, registration) =
                (designator.to_owned(), registration.map(str::to_owned));
            let entry = TypeOfTrace {
                designator,
                registration,
            };
            (address, entry)
        });
        let sent = |address, callsign| {
            // 9 and 16 send none.
            let all = [
                (1, "OEXNC"),
                (2, "OMDOM"),
                (3, "N10100"),
                (9, ""),
                (16, ""),
                (17, "OO-SNL"),
            ];
            all.map(|(address, text)| (address, packed(text)))
                .contains(&(address, callsign))
        };
        let registry = Registry::read(&path, BTreeMap::from(of_traces), sent);
        std::fs::remove_file(&path).unwrap();
        let registry = registry.unwrap();
        let expected = [
            // Another aircraft has the address since.
            (1, "G2CA", None),
            // The aircraft sends the registration that OpenSky gives.
            (2, "AS50", Some("H125")),
            // Another aircraft has the registration since.
            (3, "GLF6", None),
            (4, "A320", Some("A320 214")),
            (5, "A320", Some("A320 214")),
            (6, "A320", Some("A320 214")),
            (7, "A20N", None),
            (8, "B738", None),
            (9, "A20N", None),
            (16, "A20N", None),
            (17, "AS50", Some("H125")),
        ];
        let expected = expected.map(|(address, designator, model)| {
            (address, (designator.to_owned(), model.map(str::to_owned)))
        });
        assert_eq!(registry.0, BTreeMap::from(expected));
    }

    #[test]
    fn a_type_takes_its_variant_then_its_quietest_proxy() {
        let aircraft = anp::aircraft();
        let by_code = "code,proxy\nA320,A320-211\nA320,A320-232\nA321,A320-211\nB744,NOT HELD\n";
        let by_configuration = "code,airframe,proxy,departure,approach\n\
            A320,A320-211,A320-211,1.0,0.5\n\
            A320,A320-211,A320-211,2.0,1.5\n\
            A320,A320-232,A320-232,-20,0\n\
            A321,A321-111,A320-211,3.0,3.0\n";
        let own = "code,proxy,departure,approach,variants\n\
            A321,A321-232,-1.0,-5.0,3\nE290,EMB190,-1.0,-5.1,2\nC25C,CNA525C,0.0,0.0,0\n";
        let substitutions = Substitutions::of(by_code, by_configuration, own, &aircraft);
        let entry = |designator: &str, model: Option<&str>| {
            (designator.to_owned(), model.map(str::to_owned))
        };
        let registry = Registry(BTreeMap::from([
            (1, entry("A320", Some("Airbus A320 211"))),
            (2, entry("A320", None)),
            (3, entry("B744", None)),
            (4, entry("DC1010", None)),
            (6, entry("A321", Some("Airbus A321 111"))),
            (7, entry("E290", None)),
            (8, entry("C25C", None)),
        ]));
        let proxy = |address| substitutions.proxy(&registry, address, &aircraft);
        let by = |name: &str, corrections, origin| {
            Ok(Proxy {
                name: name.to_owned(),
                corrections,
                origin,
            })
        };
        let of = |name: &str, corrections| by(name, corrections, Origin::Published);
        assert_eq!(proxy(1), of("A320-211", [1.5, 1.0]));
        assert_eq!(proxy(2), of("A320-232", [-20.0, 0.0]));
        assert_eq!(proxy(3), Err(Unknown::Proxy("B744".to_owned())));
        assert_eq!(proxy(4), of("DC1010", [0.0, 0.0]));
        assert_eq!(proxy(5), Err(Unknown::Type));
        // The table of the project, before that of EASA then alone.
        assert_eq!(proxy(6), by("A321-232", [-1.0, -5.0], Origin::Project));
        assert_eq!(proxy(7), by("EMB190", [-1.0, -5.1], Origin::ProjectFar));
        assert_eq!(proxy(8), of("CNA525C", [0.0, 0.0]));
    }

    #[test]
    fn the_quietest_is_so_with_its_correction() {
        let aircraft = anp::aircraft();
        // A small aircraft with a larger correction than a large one.
        let by_code = "code,proxy\nX,CNA172\nX,747400\n";
        let by_configuration = "code,airframe,proxy,departure,approach\n\
            X,A,CNA172,5.0,5.0\nX,B,747400,2.0,2.0\n";
        let own = "code,proxy,departure,approach,variants\n";
        let substitutions = Substitutions::of(by_code, by_configuration, own, &aircraft);
        let registry = Registry(BTreeMap::from([(1, ("X".to_owned(), None))]));
        let proxy = substitutions.proxy(&registry, 1, &aircraft).unwrap();
        assert_eq!(proxy.name, "CNA172");
    }

    #[test]
    fn a_designator_has_two_to_four_capitals_or_digits() {
        assert!(["B2", "A20N"].into_iter().all(is_designator));
        assert!(
            !["", "A", "ABCDE", "a320", "A-20"]
                .into_iter()
                .any(is_designator)
        );
    }

    #[test]
    fn the_tables_of_the_program_give_each_phase_its_correction() {
        let aircraft = anp::aircraft();
        let registry = Registry(BTreeMap::from([(1, ("YA42".to_owned(), None))]));
        let proxy = Substitutions::read(&aircraft).proxy(&registry, 1, &aircraft);
        // The mean of its four configurations.
        let expected = Proxy {
            name: "727EM1".to_owned(),
            corrections: [-2.925, 3.25],
            origin: Origin::Published,
        };
        assert_eq!(proxy, Ok(expected));
    }

    #[test]
    fn every_type_of_the_table_of_the_project_can_be_computed() {
        let aircraft = anp::aircraft();
        let substitutions = Substitutions::read(&aircraft);
        let own = Table::read(include_str!("../reference/own-substitutions/by_code.csv"));
        for row in &own.0 {
            let registry = Registry(BTreeMap::from([(1, (row[0].to_owned(), None))]));
            let proxy = substitutions.proxy(&registry, 1, &aircraft).unwrap();
            assert_eq!(proxy.name, row[1]);
            assert!(aircraft[&proxy.name].is_usable(), "{}", &row[0]);
            match &row[0] {
                "C208" => assert_eq!(proxy.origin, Origin::Published),
                "C172" => assert_eq!(proxy.origin, Origin::Project),
                "C152" => assert_eq!(proxy.origin, Origin::ProjectFar),
                _ => {}
            }
        }
    }

    #[test]
    fn the_calibration_corrects_the_levels_of_the_aircraft_measured() {
        let aircraft = anp::aircraft();
        let substitutions = Substitutions::read(&aircraft);
        let corrections = |name: &str, tables| {
            let proxy = Proxy {
                name: name.to_owned(),
                corrections: [0.5, -0.5],
                origin: Origin::Published,
            };
            substitutions.corrections(&proxy, tables)
        };
        let calibrated = |name| corrections(name, Tables::Calibrated);
        assert_eq!(corrections("767300", Tables::Official), [0.5, -0.5]);
        assert_eq!(calibrated("767300"), [-0.5, 0.7]);
        // A propeller aircraft was not measured: its levels stay the same.
        assert_eq!(calibrated("CNA172"), [0.5, -0.5]);
    }
}
