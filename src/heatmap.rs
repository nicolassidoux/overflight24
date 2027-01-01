//! The heatmaps of adsb.lol: where every aircraft of the world was, every 10 seconds, in 48 files a day. They are not
//! documented: their shape is that written by readsb (`handleHeatmap`, in its `globe_index.c`).

use anyhow::{Context, Result, bail};

use crate::place::LatLon;

/// The files of a day, one for each half hour.
pub const FILES: u32 = 48;
const FILE_MS: i64 = 1_800_000;
const SLICE_MS: i64 = 10_000;
/// Stands for an address where a slice begins.
const SLICE: u32 = 0x0e7f_7c9d;
/// A latitude from here on, in millionths of a degree, is not one: the entry gives a callsign and a type.
const NOT_A_LATITUDE: i32 = 1 << 30;
/// Set in an address that is not one of ICAO.
const NOT_ICAO: u32 = 1 << 24;

/// Gives each aircraft of a file, with the instant of its slice and its position. Refuses a file that lacks a slice.
pub fn read(plain: &[u8], half_hour: i64, mut see: impl FnMut(u32, i64, LatLon)) -> Result<()> {
    let (entries, rest) = plain.as_chunks::<16>();
    let start = half_hour * FILE_MS;
    // The file begins with the places of its slices, which do not serve.
    let mut slices = 0;
    for entry in entries {
        let word =
            |i: usize| u32::from_le_bytes([entry[i], entry[i + 1], entry[i + 2], entry[i + 3]]);
        let (address, lat, lon) = (word(0), word(4), word(8));
        if address == SLICE {
            let ms = (i64::from(lat) << 32) | i64::from(lon);
            if ms != start + slices * SLICE_MS {
                bail!("a heatmap has a slice out of its place");
            }
            slices += 1;
            continue;
        }
        let (lat, lon) = (lat as i32, lon as i32);
        if slices == 0 || lat >= NOT_A_LATITUDE || address & NOT_ICAO != 0 {
            continue;
        }
        let at = LatLon {
            lat: f64::from(lat) / 1e6,
            lon: f64::from(lon) / 1e6,
        };
        // The highest bits tell how the position was received.
        see(address & 0xff_ffff, start + (slices - 1) * SLICE_MS, at);
    }
    (rest.is_empty() && slices == FILE_MS / SLICE_MS)
        .then_some(())
        .context("a heatmap is incomplete")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn entry(address: u32, lat: i32, lon: i32) -> Vec<u8> {
        let words = [address, lat as u32, lon as u32, 0];
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn slice(ms: i64) -> Vec<u8> {
        entry(SLICE, (ms >> 32) as i32, ms as i32)
    }

    /// A heatmap that shows these aircraft in its last slice.
    pub fn file(half_hour: i64, seen: &[(u32, LatLon)]) -> Vec<u8> {
        // A place of a slice, that looks like an aircraft.
        let mut file = entry(180, 1, 1);
        for i in 0..180 {
            file.extend(slice(half_hour * FILE_MS + i * SLICE_MS));
        }
        for (address, at) in seen {
            let degrees = |x: f64| (x * 1e6).round() as i32;
            file.extend(entry(*address, degrees(at.lat), degrees(at.lon)));
        }
        file
    }

    #[test]
    fn the_aircraft_of_each_slice_are_given() {
        const HALF_HOUR: i64 = 990_000;
        let start = HALF_HOUR * FILE_MS;
        let at = LatLon {
            lat: -48.35,
            lon: 11.79,
        };
        let mut file = file(HALF_HOUR, &[(0x1000_0000 | 0x3c_6444, at)]);
        file.extend(entry(0x3c_6444, NOT_A_LATITUDE, 0));
        file.extend(entry(NOT_ICAO | 0x3c_6445, 48_000_000, 11_000_000));
        let read = |file: &[u8]| {
            let mut seen = Vec::new();
            read(file, HALF_HOUR, |address, ms, at| {
                seen.push((address, ms, at))
            })
            .map(|()| seen)
        };
        assert_eq!(read(&file).unwrap(), [(0x3c_6444, start + 1_790_000, at)]);
        let slice = 16;
        let without_first = [&file[..slice], &file[2 * slice..]].concat();
        assert!(read(&without_first).is_err());
        let without_last = &file[..180 * slice];
        assert!(read(without_last).is_err());
        assert!(read(&file[..file.len() - 1]).is_err());
        assert!(read(&[]).is_err());
    }
}
