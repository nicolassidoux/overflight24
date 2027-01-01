//! The command line.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Parser, ValueEnum, value_parser};

use crate::card::Address;
use crate::time::{Hour, Period};
use crate::types::Tables;

/// The noise tables of the aircraft (ANP) that a run computes the maps with.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum AnpData {
    /// Those of the European Union, by which the maps follow ECAC Doc 29
    Official,
    /// The same, corrected by what noise stations measured, a value for each aircraft and phase of flight
    Calibrated,
    /// The maps of both, in the same page: the sound is computed twice
    Both,
}

impl AnpData {
    pub fn tables(self) -> &'static [Tables] {
        match self {
            Self::Official => &[Tables::Official],
            Self::Calibrated => &[Tables::Calibrated],
            Self::Both => &[Tables::Official, Tables::Calibrated],
        }
    }
}

/// Maps the noise of aircraft around a place, from the tracks they broadcast.
#[derive(Parser)]
#[command(version)]
pub struct Args {
    /// The IATA code of an airport (MUC), or a position in degrees (48.35,11.79)
    #[arg(allow_hyphen_values = true)]
    pub place: String,
    /// The radius of the map, in km
    #[arg(long, default_value_t = 100, value_parser = value_parser!(u32).range(1..=500))]
    pub radius: u32,
    /// The side of a cell of the map, in m
    #[arg(long, default_value_t = 250, value_parser = value_parser!(u32).range(10..=10_000))]
    pub resolution: u32,
    /// The first day or hour, in UTC (2026-07-01 or 2026-07-01T06)
    #[arg(long, value_parser = Hour::first)]
    pub from: Hour,
    /// The last day or hour, included, in UTC (2026-07-31 or 2026-07-31T21)
    #[arg(long, value_parser = Hour::last)]
    pub to: Hour,
    /// Keep the downloads in this folder, and use those already there
    #[arg(long, value_name = "FOLDER", default_value = "data")]
    pub storage: PathBuf,
    /// The noise tables of the aircraft
    #[arg(long, value_name = "TABLES", value_enum, default_value_t = AnpData::Official)]
    pub anp_data: AnpData,
    /// Compute the sound far from the aircraft by blocks of cells, a little less exact: for a
    /// computer without a suitable graphics card, with --cpu and cells of 500 m at most
    #[arg(long)]
    pub fast: bool,
    /// Compute the sound by the processor even if a graphics card could: slower, with the same result
    #[arg(long)]
    pub cpu: bool,
    /// The graphics card that computes the sound, and no other [default: the best that can]
    #[arg(long, value_name = "ADDRESS", conflicts_with = "cpu", help = GPU)]
    pub gpu: Option<Address>,
    /// Also write every pass heard at the points of this file, a table with the columns name, lat and lon; with `--anp-data both`, at its official level
    #[arg(long, value_name = "FILE")]
    pub points: Option<PathBuf>,
    /// Write the page in this folder
    #[arg(long, value_name = "FOLDER", default_value = ".")]
    pub output: PathBuf,
    /// Do not open the page in the browser at the end
    #[arg(long)]
    pub no_browser: bool,
    /// The number of threads [default: one for each processor]
    #[arg(long, value_parser = jobs)]
    pub jobs: Option<usize>,
    /// Start without asking for a confirmation
    #[arg(long)]
    pub yes: bool,
}

/// The help of `--gpu`: where to find the address of a card, whatever its brand.
#[cfg(not(windows))]
const GPU: &str = "Compute the sound by this graphics card and no other, given by its address, such as 01:00.0, as the command `lspci` tells it [default: the best that can]";
/// Windows counts in decimal: the example tells that an address does not.
#[cfg(windows)]
const GPU: &str = "Compute the sound by this graphics card and no other, given by its address: 0a:00.0 for \"PCI bus 10, device 0, function 0\", as told in PowerShell by `Get-PnpDevice -Class Display | Get-PnpDeviceProperty -KeyName DEVPKEY_Device_LocationInfo | select Data` [default: the best that can]";

/// Wider cells, in metres, leave the fast computation too few blocks to gain from.
const FAST_M: u32 = 500;

/// The memory grows with the cells, by some 500 bytes each, and up to 850 for the fast computation, on 8 threads; and with
/// `--anp-data both`, by 44 more for each map, that of the period and those of the flows.
const MOST_CELLS: u64 = 30_000_000;
const MOST_CELLS_FAST: u64 = 18_000_000;

impl Args {
    pub fn check_fast(&self) -> Result<()> {
        // Asked on every computer, for the same command to give the same result everywhere.
        if self.fast && !self.cpu {
            bail!(
                "--fast is less exact and does without the graphics card, which is as fast and exact: leave it out, or add --cpu if there is no such card"
            );
        }
        if self.fast && self.resolution > FAST_M {
            bail!(
                "--fast gains nothing with cells of {} m: leave it out, or take cells of {FAST_M} m at most",
                self.resolution
            );
        }
        Ok(())
    }

    pub fn check_cells(&self) -> Result<()> {
        let side = 2_000 * u64::from(self.radius) / u64::from(self.resolution);
        let most = if self.fast {
            MOST_CELLS_FAST
        } else {
            MOST_CELLS
        };
        if side * side > most {
            bail!(
                "{} million cells, {} at most: widen the cells or narrow the map",
                side * side / 1_000_000,
                most / 1_000_000
            );
        }
        Ok(())
    }

    pub fn period(&self) -> Result<Period> {
        if self.to < self.from {
            bail!("--to is before --from");
        }
        Ok(Period {
            first: self.from,
            last: self.to,
        })
    }
}

fn jobs(text: &str) -> Result<usize, &'static str> {
    text.parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("expected a number above 0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_not_asked_with_the_processor() {
        let parsed = |options: &str| {
            let given = "overflight MUC --from 2026-07-01 --to 2026-07-01 ".to_owned() + options;
            Args::try_parse_from(given.split(' '))
        };
        assert_eq!(parsed("--gpu 01:00.0").unwrap().gpu, "01:00.0".parse().ok());
        assert!(parsed("--gpu 01:00.0 --cpu").is_err());
        assert!(parsed("--gpu 2080").is_err());
    }

    #[test]
    fn the_fast_computation_is_asked_with_the_processor() {
        let check = |options: &str| {
            let given = "overflight MUC --from 2026-07-01 --to 2026-07-01 --resolution 250";
            let args = Args::try_parse_from(given.split(' ').chain(options.split(' ')));
            args.unwrap().check_fast()
        };
        assert!(check("--cpu").is_ok() && check("--fast --cpu").is_ok());
        // With the cells by default too.
        let args = "overflight MUC --from 2026-07-01 --to 2026-07-01 --fast --cpu";
        let args = Args::try_parse_from(args.split(' ')).unwrap();
        assert!(args.check_fast().is_ok());
        assert!(
            check("--fast")
                .unwrap_err()
                .to_string()
                .contains("add --cpu")
        );
    }

    #[test]
    fn the_fast_computation_is_refused_with_wide_cells() {
        let check = |side: &str| {
            let given =
                "overflight MUC --from 2026-07-01 --to 2026-07-01 --fast --cpu --resolution";
            let args = Args::try_parse_from(given.split(' ').chain([side])).unwrap();
            args.check_fast()
        };
        assert!(check("500").is_ok());
        assert!(
            check("501")
                .unwrap_err()
                .to_string()
                .contains("500 m at most")
        );
    }

    #[test]
    fn a_map_of_too_many_cells_is_refused() {
        let check = |options: &str| {
            let given = "overflight MUC --from 2026-07-01 --to 2026-07-01 ".to_owned() + options;
            let args = Args::try_parse_from(given.split(' ')).unwrap();
            args.check_cells().map_err(|error| error.to_string())
        };
        // 5,405 cells on a side, then 5,555; 4,166, then 4,255.
        assert_eq!(check("--resolution 37"), Ok(()));
        let refused = check("--resolution 36").unwrap_err();
        assert!(refused.starts_with("30 million cells, 30 at most"));
        assert_eq!(check("--resolution 48 --fast"), Ok(()));
        let refused = check("--resolution 47 --fast").unwrap_err();
        assert!(refused.starts_with("18 million cells, 18 at most"));
        assert!(check("--radius 500 --resolution 10").is_err());
    }

    #[test]
    fn a_period_ends_after_it_begins() {
        let period = |from: &str, to: &str| {
            let given = ["overflight", "MUC", "--from", from, "--to", to];
            Args::try_parse_from(given).unwrap().period()
        };
        let hour = |hours: i64| Hour(20_635 * 24 + hours);
        for (to, last) in [("2026-07-01T06", 6), ("2026-07-01T07", 7)] {
            let found = period("2026-07-01T06", to).unwrap();
            assert_eq!((found.first, found.last), (hour(6), hour(last)));
        }
        assert!(period("2026-07-02", "2026-07-01").is_err());
    }

    #[test]
    fn the_threads_are_one_at_least() {
        assert_eq!((jobs("1"), jobs("12")), (Ok(1), Ok(12)));
        assert!(jobs("0").is_err() && jobs("-1").is_err());
    }

    #[test]
    fn the_noise_tables_are_those_asked_for() {
        use Tables::{Calibrated, Official};
        assert_eq!(AnpData::Official.tables(), [Official]);
        assert_eq!(AnpData::Calibrated.tables(), [Calibrated]);
        assert_eq!(AnpData::Both.tables(), [Official, Calibrated]);
    }
}
