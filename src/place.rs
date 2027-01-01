//! The place the map is centred on.

use anyhow::{Context, Result, bail};
use libm::{asin, atan2, cos, sin};

use crate::storage::Storage;

const AIRPORTS: &str = "https://davidmegginson.github.io/ourairports-data/airports.csv";
const EARTH_RADIUS_KM: f64 = 6371.0088;

/// A position, in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug)]
pub struct Place {
    /// Short, for the names of the files.
    pub id: String,
    pub name: String,
    pub at: LatLon,
}

impl LatLon {
    /// Refuses what lies beyond the UTM zones.
    pub fn new(lat: f64, lon: f64) -> Result<Self> {
        if !(-80.0..=84.0).contains(&lat) || !(-180.0..180.0).contains(&lon) {
            bail!(
                "the position {lat},{lon} is out of range: latitude -80 to 84, longitude -180 to 180"
            );
        }
        Ok(Self { lat, lon })
    }

    /// The great circle distance, on a sphere.
    pub fn distance_km(self, other: Self) -> f64 {
        let (a, b) = (self.lat.to_radians(), other.lat.to_radians());
        let half = |x: f64| {
            let sine = sin(x / 2.0);
            sine * sine
        };
        let h = half(b - a) + cos(a) * cos(b) * half((other.lon - self.lon).to_radians());
        2.0 * EARTH_RADIUS_KM * asin(h.sqrt().min(1.0))
    }

    /// The position reached after some km along a track, in degrees from the north, on a sphere.
    pub fn ahead(self, track: f64, km: f64) -> Self {
        let (lat, track, angle) = (
            self.lat.to_radians(),
            track.to_radians(),
            km / EARTH_RADIUS_KM,
        );
        let up = sin(lat) * cos(angle) + cos(lat) * sin(angle) * cos(track);
        let turn = atan2(
            sin(track) * sin(angle) * cos(lat),
            cos(angle) - sin(lat) * up,
        );
        let lon = (self.lon + turn.to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
        Self {
            lat: asin(up.clamp(-1.0, 1.0)).to_degrees(),
            lon,
        }
    }
}

/// Reads a position, or finds the airport of an IATA code.
pub fn find(text: &str, storage: &Storage) -> Result<Place> {
    if let Some((lat, lon)) = text.split_once(',') {
        let read = |x: &str| {
            x.trim()
                .parse()
                .with_context(|| format!("`{text}` is not a position such as 48.35,11.79"))
        };
        return Ok(Place {
            id: text.replace(',', "_").replace(' ', ""),
            name: text.to_owned(),
            at: LatLon::new(read(lat)?, read(lon)?)?,
        });
    }
    airport(text, &storage.index("airports.csv", AIRPORTS)?)
}

fn airport(code: &str, table: &str) -> Result<Place> {
    let mut reader = csv::Reader::from_reader(table.as_bytes());
    let header = reader.headers()?.clone();
    let column = |name| {
        header
            .iter()
            .position(|h| h == name)
            .with_context(|| format!("airports: no column `{name}`"))
    };
    let (iata, name) = (column("iata_code")?, column("name")?);
    let (lat, lon) = (column("latitude_deg")?, column("longitude_deg")?);
    for row in reader.records() {
        let row = row.context("airports")?;
        if !code.is_empty() && row[iata].eq_ignore_ascii_case(code) {
            let at = LatLon::new(row[lat].parse()?, row[lon].parse()?)?;
            return Ok(Place {
                id: row[iata].to_owned(),
                name: format!("{} ({})", &row[name], &row[iata]),
                at,
            });
        }
    }
    bail!("no airport has the IATA code `{code}`");
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\"name\",\"latitude_deg\",\"longitude_deg\",\"iata_code\"\n\"No code\",1,2,\n\"Munich, Airport\",48.353802,11.7861,\"MUC\"\n";

    #[test]
    fn an_airport_is_found_by_its_code() {
        let place = airport("muc", TABLE).unwrap();
        assert_eq!(
            (place.name.as_str(), place.at.lat),
            ("Munich, Airport (MUC)", 48.353802)
        );
        assert!(airport("XXX", TABLE).is_err());
        assert!(airport("", TABLE).is_err());
    }

    #[test]
    fn a_position_out_of_range_is_refused() {
        assert!(
            LatLon::new(85.0, 0.0).is_err()
                && LatLon::new(0.0, 180.0).is_err()
                && LatLon::new(f64::NAN, 0.0).is_err()
        );
    }

    #[test]
    fn a_degree_of_latitude_is_111_km() {
        let d = LatLon {
            lat: 48.0,
            lon: 11.0,
        }
        .distance_km(LatLon {
            lat: 49.0,
            lon: 11.0,
        });
        assert!((d - 111.195).abs() < 0.001, "{d}");
    }

    #[test]
    fn going_ahead_and_measuring_agree() {
        let from = LatLon {
            lat: 48.0,
            lon: 179.5,
        };
        let to = from.ahead(60.0, 100.0);
        assert!(
            (from.distance_km(to) - 100.0).abs() < 1e-6 && to.lat > 48.0 && to.lon < -179.0,
            "{to:?}"
        );
    }
}
