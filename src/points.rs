//! The passes heard at chosen points, one by one, to compare them with those a noise station measures.

use std::path::Path;

use anyhow::{Context, Result};

use crate::anp::Phase;
use crate::exposure::Pass;
use crate::grid::{Grid, Point};
use crate::place::LatLon;

/// A place where every pass is told.
pub struct Listener {
    pub name: String,
    pub at: Point,
    pub cell: usize,
}

/// A pass at a listener, with the aircraft it is of.
pub struct Told {
    pub listener: usize,
    pub pass: Pass,
    pub address: u32,
    /// The aircraft of the noise tables that stands for it.
    pub proxy: String,
}

/// Reads the points. Refuses one that is not on the map.
pub fn read(path: &Path, grid: &Grid) -> Result<Vec<Listener>> {
    let named = || path.display().to_string();
    let mut reader = csv::Reader::from_path(path).with_context(named)?;
    reader
        .deserialize()
        .map(|row| {
            let (name, lat, lon): (String, f64, f64) = row.with_context(named)?;
            let at = grid.plane.project(LatLon::new(lat, lon)?);
            let cell = grid
                .cell_at(at)
                .with_context(|| format!("the point {name} is not on the map"))?;
            Ok(Listener { name, at, cell })
        })
        .collect()
}

/// The table of the passes, by point then in the order of time.
pub fn table(listeners: &[Listener], mut told: Vec<Told>) -> Result<String> {
    told.sort_by_key(|told| (told.listener, told.pass.ms, told.address));
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record([
        "point",
        "utc",
        "address",
        "proxy",
        "phase",
        "distance_m",
        "lamax_db",
        "sel_db",
    ])?;
    for told in &told {
        let pass = &told.pass;
        let utc = jiff::Timestamp::from_millisecond(pass.ms)?;
        writer.write_record([
            listeners[told.listener].name.clone(),
            format!("{utc:.3}"),
            format!("{:06x}", told.address),
            told.proxy.clone(),
            match pass.phase {
                Phase::Departure => "departure".to_owned(),
                Phase::Approach => "approach".to_owned(),
            },
            format!("{:.0}", pass.distance),
            format!("{:.2}", pass.level),
            format!("{:.2}", 10.0 * libm::log10(pass.energy)),
        ])?;
    }
    Ok(String::from_utf8(writer.into_inner()?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        let centre = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        Grid::new(centre, 5, 100)
    }

    fn read_text(text: &str, name: &str) -> Result<Vec<Listener>> {
        let name = format!("overflight-points-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        let read = read(&path, &grid());
        std::fs::remove_file(&path).unwrap();
        read
    }

    #[test]
    fn the_points_are_read_with_their_places() {
        let text = "name,lat,lon\nhome,48.35,11.79\nnorth,48.38,11.79\n";
        let points = read_text(text, "good").unwrap();
        let names: Vec<_> = points.iter().map(|point| point.name.as_str()).collect();
        assert_eq!(names, ["home", "north"]);
        // One at the centre of the map, the other 0.03 degree to its north.
        let centre = grid().centre;
        let away = [0, 1].map(|i| centre.distance(points[i].at));
        assert!(
            away[0] < 0.001 && (away[1] - 3_336.0).abs() < 10.0,
            "{away:?}"
        );
        assert!(points[1].at.north > centre.north + 3_000.0);
        for point in &points {
            assert_eq!(Some(point.cell), grid().cell_at(point.at));
        }
        // Out of the map, out of the Earth, not a number.
        for (name, place) in [
            ("far", "49.0,11.79"),
            ("out", "98.0,11.79"),
            ("text", "a,11.79"),
        ] {
            assert!(read_text(&format!("name,lat,lon\nx,{place}\n"), name).is_err());
        }
    }

    #[test]
    fn the_passes_are_told_by_point_then_in_the_order_of_time() {
        let points = read_text("name,lat,lon\na,48.35,11.79\nb,48.36,11.79\n", "table").unwrap();
        let told = |listener, ms, address, phase| Told {
            listener,
            pass: Pass {
                ms,
                phase,
                distance: 1234.4,
                level: 71.234,
                energy: 1e8,
            },
            address,
            proxy: "A320-211".to_owned(),
        };
        let (up, down) = (Phase::Departure, Phase::Approach);
        let all = vec![
            told(1, 0, 1, up),
            told(0, 2_500, 0xabc, down),
            told(0, 2_500, 0xab, up),
            told(0, 1_000, 0x4_00000, up),
        ];
        let expected = "point,utc,address,proxy,phase,distance_m,lamax_db,sel_db
a,1970-01-01T00:00:01.000Z,400000,A320-211,departure,1234,71.23,80.00
a,1970-01-01T00:00:02.500Z,0000ab,A320-211,departure,1234,71.23,80.00
a,1970-01-01T00:00:02.500Z,000abc,A320-211,approach,1234,71.23,80.00
b,1970-01-01T00:00:00.000Z,000001,A320-211,departure,1234,71.23,80.00
";
        assert_eq!(table(&points, all).unwrap(), expected);
    }
}
