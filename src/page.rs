//! The page: one HTML file that carries all it shows but the base map.

use std::io::Write;

use anyhow::Result;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use rayon::prelude::*;
use serde_json::json;

use crate::compute::Computed;
use crate::exposure::LEVELS;
use crate::grid::Grid;
use crate::maps::Map;
use crate::summary::{self, LDEN_CONTOURS, LNIGHT_CONTOURS, PASS_CONTOURS, Summary, escaped};
use crate::types::Tables;

const LEAFLET_CSS: &str = include_str!("page/leaflet/leaflet.css");
const LEAFLET_JS: &str = include_str!("page/leaflet/leaflet.js");
const LEAFLET_LICENSE: &str = include_str!("page/leaflet/LICENSE");
const PAGE_CSS: &str = include_str!("page/page.css");
const PAGE_JS: &str = include_str!("page/page.js");
/// The level of a cell outside the map, or where none is known.
const OUTSIDE: i16 = i16::MIN;

pub fn write(
    title: &str,
    period: &str,
    grid: &Grid,
    tables: &[Tables],
    computed: &Computed,
    summary: &Summary,
    is_fast: bool,
) -> String {
    let Computed {
        maps, reception, ..
    } = computed;
    let one = |i: usize| {
        let data: Vec<String> = maps.iter().map(|maps| data(grid, &maps[i])).collect();
        let Map {
            name,
            hours,
            nights,
            ..
        } = &maps[0][i];
        json!({ "name": name, "hours": hours, "nights": nights, "data": data })
    };
    let maps: Vec<_> = (0..maps[0].len()).into_par_iter().map(one).collect();
    let tables: Vec<_> = tables.iter().map(|tables| summary::name(*tables)).collect();
    let view = json!({
        "levels": LEVELS,
        "fast": is_fast,
        "tables": tables,
        "contours": { "lden": LDEN_CONTOURS, "lnight": LNIGHT_CONTOURS, "passes": PASS_CONTOURS },
        "grid": {
            "east": grid.origin.east, "north": grid.origin.north, "side": grid.side,
            "columns": grid.columns, "rows": grid.rows,
            "centre": [grid.centre.east, grid.centre.north],
        },
        "plane": grid.plane.series(),
        "maps": maps,
        "reception": packed(&reception.iter().map(|of| *of as u8).collect::<Vec<_>>()),
    });
    // In a script, `<` could close it.
    let view = view.to_string().replace('<', "\\u003c");
    let (title, period, summary) = (escaped(title), escaped(period), summary.html());
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
{LEAFLET_CSS}
{PAGE_CSS}</style>
</head>
<body>
<div id="map"></div>
<div id="heading" class="box">
<div id="label">{title}</div>
<div>{period}</div>
<select id="maps" aria-label="The map shown"></select>
<select id="metric" aria-label="The metric shown"></select>
</div>
<div id="legend" class="box"></div>
<div id="summary" hidden>
<button id="close" type="button" aria-label="Close">×</button>
{summary}</div>
<noscript>This page needs JavaScript.</noscript>
<!-- Leaflet 1.9.4, carried in this page under its licence:
{LEAFLET_LICENSE}-->
<script>
{LEAFLET_JS}
</script>
<script>
const VIEW = {view};
{PAGE_JS}</script>
</body>
</html>
"##
    )
}

/// The values of a map as `page.js` reads them.
fn data(grid: &Grid, map: &Map) -> String {
    let mut bytes = Vec::with_capacity(grid.len() * (6 + 4 * LEVELS.len()));
    for levels in [&map.lden, &map.lnight, &map.laeq] {
        for (cell, level) in levels.iter().enumerate() {
            let tenths = if grid.holds(cell) && !level.is_nan() {
                (level * 10.0).round() as i16
            } else {
                OUTSIDE
            };
            bytes.extend(tenths.to_le_bytes());
        }
    }
    for passes in &map.passes {
        bytes.extend(passes.iter().flat_map(|count| count.to_le_bytes()));
    }
    packed(&bytes)
}

/// Compressed, then in text.
fn packed(bytes: &[u8]) -> String {
    base64(&deflated(bytes).expect("writing in memory does not fail"))
}

fn deflated(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * i) & 63) as usize];
            text.push(if i <= chunk.len() { digit as char } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::LatLon;
    use std::io::Read;

    #[test]
    fn base64_as_in_its_rfc() {
        let encoded =
            ["", "f", "fo", "foo", "foob", "fooba", "foobar"].map(|t| base64(t.as_bytes()));
        assert_eq!(
            encoded,
            [
                "", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy"
            ]
        );
    }

    #[test]
    fn the_page_carries_the_values_of_the_maps() {
        let centre = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(centre, 5, 1000);
        let outside = (0..grid.len()).find(|cell| !grid.holds(*cell)).unwrap();
        let mut inside = (0..grid.len()).filter(|cell| grid.holds(*cell));
        let [heard, unknown] = [inside.next().unwrap(), inside.next().unwrap()];
        let mut lden = vec![0.0; grid.len()];
        (lden[outside], lden[heard], lden[unknown]) = (33.0, 54.26, f64::NAN);
        let map = Map {
            name: "Flow <080°>".to_owned(),
            hours: 3,
            nights: 1,
            lden,
            lnight: vec![0.0; grid.len()],
            laeq: vec![0.0; grid.len()],
            passes: std::array::from_fn(|level| vec![level as u32; grid.len()]),
        };
        let text = data(&grid, &map);
        // What the text holds, read back by its digits.
        let mut bits = String::new();
        for digit in text.trim_end_matches('=').chars() {
            let value = ('A'..='Z')
                .chain('a'..='z')
                .chain('0'..='9')
                .chain(['+', '/'])
                .position(|c| c == digit);
            bits += &format!("{:06b}", value.unwrap());
        }
        let bytes: Vec<u8> = (0..bits.len() / 8)
            .map(|i| u8::from_str_radix(&bits[8 * i..8 * i + 8], 2).unwrap())
            .collect();
        let mut plain = Vec::new();
        flate2::read::ZlibDecoder::new(&bytes[..])
            .read_to_end(&mut plain)
            .unwrap();
        assert_eq!(plain.len(), grid.len() * (6 + 4 * LEVELS.len()));
        let tenths = |cell: usize| i16::from_le_bytes([plain[2 * cell], plain[2 * cell + 1]]);
        assert_eq!(
            [outside, heard, unknown].map(tenths),
            [OUTSIDE, 543, OUTSIDE]
        );
        assert_eq!(
            plain[plain.len() - 4..],
            (LEVELS.len() as u32 - 1).to_le_bytes()
        );

        let computed = Computed {
            maps: vec![vec![map]],
            reception: Vec::new(),
            told: Vec::new(),
        };
        let summary = Summary::new("The summary".to_owned());
        let page = write(
            "A & B",
            "July",
            &grid,
            &[Tables::Official],
            &computed,
            &summary,
            false,
        );
        assert!(page.starts_with("<!DOCTYPE html>") && page.ends_with("</html>\n"));
        assert!(page.contains("<title>A &amp; B</title>") && page.contains(&summary.html()));
        let view = page
            .split_once("const VIEW = ")
            .unwrap()
            .1
            .split_once(";\n")
            .unwrap()
            .0;
        assert!(!view.contains('<'));
        let view: serde_json::Value = serde_json::from_str(view).unwrap();
        assert_eq!(
            view["maps"][0],
            json!({ "name": "Flow <080°>", "hours": 3, "nights": 1, "data": [text] })
        );
        assert_eq!(view["tables"], json!(["Official"]));
    }
}
