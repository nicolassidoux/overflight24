//! The ground under each cell: its elevation, and the undulation of the geoid.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};

use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;

use crate::grid::{Grid, Point};
use crate::inputs::Inputs;
use crate::place::LatLon;

/// The value of a sample without a height.
const MISSING: f32 = -32_767.0;
/// Sums are made of whole micrometres, so that no order changes them.
const UNITS: f64 = 1e6;
/// Along a row of a tile, the samples are placed by blocks of this many, on the line between the exact places of its two ends.
/// The line leaves the parallel by under 0.2 m, as a tile has samples at most 32 m apart: one closer than `MARGIN_M` to the
/// edge of a cell is placed exactly too, so that every sample is in its own cell. Both chosen by us.
const STRIDE: usize = 32;
const MARGIN_M: f64 = 1.0;

/// A GeoTIFF of heights in metres, whose samples are points.
struct Raster {
    west: f64,
    north: f64,
    /// Degrees between two samples.
    step: (f64, f64),
    columns: usize,
    rows: usize,
    heights: Vec<f32>,
}

/// The height of the ground of each cell over the ellipsoid, in metres, which GNSS altitudes refer to; and over the sea.
pub struct Terrain {
    pub ellipsoid: Vec<f64>,
    pub sea: Vec<f64>,
    /// The highest cell of the map, over the ellipsoid.
    pub highest: f64,
}

impl Raster {
    fn open(path: &Path, bounds: &Bounds) -> Result<Self> {
        Self::read(path, bounds).with_context(|| path.display().to_string())
    }

    /// Reads the parts of the file that hold a sample within the bounds, or beside one; the others are left as not a number.
    fn read(path: &Path, bounds: &Bounds) -> Result<Self> {
        let mut file = Decoder::new(BufReader::new(File::open(path)?))?;
        let (columns, rows) = file.dimensions()?;
        let tie = file.get_tag_f64_vec(Tag::ModelTiepointTag)?;
        let scale = file.get_tag_f64_vec(Tag::ModelPixelScaleTag)?;
        // GeoKey 1025, raster type: 2 says that a value is that of a point, not of a surface.
        let keys = file.get_tag_u32_vec(Tag::GeoKeyDirectoryTag)?;
        let points = keys
            .as_chunks::<4>()
            .0
            .iter()
            .any(|key| key[0] == 1025 && key[3] == 2);
        if tie.len() != 6 || tie[0] != 0.0 || tie[1] != 0.0 || scale.len() < 2 || !points {
            bail!("not laid out as expected");
        }
        let part = file.chunk_dimensions();
        let (columns, rows) = (columns as usize, rows as usize);
        let (width, height) = (part.0 as usize, part.1 as usize);
        let mut raster = Self {
            west: tie[3],
            north: tie[4],
            step: (scale[0], scale[1]),
            columns,
            rows,
            heights: vec![f32::NAN; columns * rows],
        };
        // A height between samples is drawn from those a step away.
        let spare = (2.0 * scale[0], 2.0 * scale[1]);
        let holds_row = |row| bounds.hold_latitude(raster.position(row, 0).lat, spare.1);
        let holds_column = |column| bounds.hold_longitude(raster.position(0, column).lon, spare.0);
        let firsts = |count: usize, size: usize, holds: &dyn Fn(usize) -> bool| -> Vec<usize> {
            (0..count)
                .step_by(size)
                .filter(|first| (*first..(first + size).min(count)).any(holds))
                .collect()
        };
        let (tops, lefts) = (
            firsts(rows, height, &holds_row),
            firsts(columns, width, &holds_column),
        );
        for top in tops {
            for left in &lefts {
                let index = top / height * columns.div_ceil(width) + left / width;
                let DecodingResult::F32(part) = file.read_chunk(index.try_into()?)? else {
                    bail!("its values are not 32-bit floats")
                };
                let wide = width.min(columns - left);
                if part.len() != wide * height.min(rows - top) {
                    bail!("not laid out as expected");
                }
                for (i, line) in part.chunks_exact(wide).enumerate() {
                    let at = (top + i) * columns + left;
                    raster.heights[at..at + wide].copy_from_slice(line);
                }
            }
        }
        Ok(raster)
    }

    fn position(&self, row: usize, column: usize) -> LatLon {
        LatLon {
            lat: self.north - row as f64 * self.step.1,
            lon: self.west + column as f64 * self.step.0,
        }
    }

    /// The value at a position, between the four samples around it; the samples of the edge serve beyond it.
    /// A raster that goes round the Earth goes on from its last column to its first.
    fn at(&self, at: LatLon) -> f64 {
        let round = self.columns as f64 * self.step.0 > 359.0;
        let turn = (at.lon - self.west).rem_euclid(360.0);
        let turn = if !round && turn > 180.0 {
            turn - 360.0
        } else {
            turn
        };
        let (x, y) = (turn / self.step.0, (self.north - at.lat) / self.step.1);
        let row = |r: f64| r.clamp(0.0, (self.rows - 1) as f64) as usize;
        let column = |c: f64| {
            if round {
                c as usize % self.columns
            } else {
                c.clamp(0.0, (self.columns - 1) as f64) as usize
            }
        };
        let value = |r: f64, c: f64| f64::from(self.heights[row(r) * self.columns + column(c)]);
        let (r, c) = (y.floor(), x.floor());
        let (down, right) = (y - r, x - c);
        let between = |a: f64, b: f64, t: f64| (1.0 - t) * a + t * b;
        between(
            between(value(r, c), value(r, c + 1.0), right),
            between(value(r + 1.0, c), value(r + 1.0, c + 1.0), right),
            down,
        )
    }

    fn holds(&self, at: LatLon) -> bool {
        let (south, east) = (
            self.north - self.rows as f64 * self.step.1,
            self.columns as f64 * self.step.0,
        );
        at.lat <= self.north && at.lat > south && (at.lon - self.west).rem_euclid(360.0) < east
    }
}

/// The latitudes and longitudes, from the centre, beyond which there is no cell.
struct Bounds {
    centre: LatLon,
    lat: f64,
    lon: f64,
}

fn across(lon: f64, from: f64) -> f64 {
    ((lon - from + 180.0).rem_euclid(360.0) - 180.0).abs()
}

impl Bounds {
    fn of(grid: &Grid) -> Self {
        let centre = grid.plane.unproject(grid.centre);
        let mut bounds = Self {
            centre,
            lat: 0.0,
            lon: 0.0,
        };
        // The furthest is on an edge; a degree of latitude is some 111 km.
        let edge = |cell: &usize| {
            let (row, column) = (cell / grid.columns, cell % grid.columns);
            row == 0 || column == 0 || row + 1 == grid.rows || column + 1 == grid.columns
        };
        let cell = 2.0 * grid.side / 111_000.0;
        for at in (0..grid.len())
            .filter(edge)
            .map(|cell| grid.plane.unproject(grid.centre_of(cell)))
        {
            bounds.lat = bounds.lat.max((at.lat - centre.lat).abs() + cell);
            let wider = cell / at.lat.to_radians().cos();
            bounds.lon = bounds.lon.max(across(at.lon, centre.lon) + wider);
        }
        bounds
    }

    /// Whether a latitude is within the bounds, or no more than `spare` degrees beyond.
    fn hold_latitude(&self, lat: f64, spare: f64) -> bool {
        (lat - self.centre.lat).abs() <= self.lat + spare
    }

    fn hold_longitude(&self, lon: f64, spare: f64) -> bool {
        across(lon, self.centre.lon) <= self.lon + spare
    }
}

/// What the tiles say of the cells, added up by every thread at once.
struct Bins {
    counts: Vec<AtomicU32>,
    sums: Vec<AtomicI64>,
    /// The height at the centre of each cell, as the bits of a number.
    middles: Vec<AtomicU64>,
}

impl Bins {
    fn new(cells: usize) -> Self {
        let cells = || (0..cells).into_par_iter();
        Self {
            counts: cells().map(|_| AtomicU32::new(0)).collect(),
            sums: cells().map(|_| AtomicI64::new(0)).collect(),
            middles: cells().map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// Adds the samples of a tile that fall in each cell, and the heights at the centres it holds.
    fn add(&self, tile: &Raster, grid: &Grid, bounds: &Bounds, centres: &[LatLon]) {
        // The columns the map may touch are the same for every row.
        let columns: Vec<usize> = (0..tile.columns)
            .filter(|column| bounds.hold_longitude(tile.position(0, *column).lon, 0.0))
            .collect();
        (0..tile.rows).into_par_iter().for_each(|row| {
            if !bounds.hold_latitude(tile.position(row, 0).lat, 0.0) {
                return;
            }
            let exact = |column| grid.plane.project(tile.position(row, column));
            // The last block, by its first column, and the places of its two ends.
            let mut last: Option<(usize, Point, Point)> = None;
            for &column in &columns {
                let height = tile.heights[row * tile.columns + column];
                if height == MISSING {
                    continue;
                }
                assert!(!height.is_nan(), "a height of the terrain was not read");
                let first = column - column % STRIDE;
                let end = first + STRIDE;
                let (a, b) = match last {
                    Some((at, a, b)) if at == first => (a, b),
                    // A block begins where the one before ends.
                    Some((at, _, b)) if at + STRIDE == first => (b, exact(end)),
                    _ => (exact(first), exact(end)),
                };
                last = Some((first, a, b));
                let share = (column - first) as f64 / STRIDE as f64;
                let mut point = Point {
                    east: a.east + share * (b.east - a.east),
                    north: a.north + share * (b.north - a.north),
                };
                if grid.to_edge(point) < MARGIN_M {
                    point = exact(column);
                }
                if let Some(cell) = grid.cell_at(point) {
                    let height = (f64::from(height) * UNITS).round() as i64;
                    self.counts[cell].fetch_add(1, Relaxed);
                    self.sums[cell].fetch_add(height, Relaxed);
                }
            }
        });
        centres.par_iter().enumerate().for_each(|(cell, centre)| {
            if tile.holds(*centre) {
                self.middles[cell].store(tile.at(*centre).to_bits(), Relaxed);
            }
        });
    }

    /// The mean of the samples of a cell; one too small to hold any takes the height at its centre. Where there is no
    /// tile, there is the sea.
    fn height(&self, cell: usize) -> f64 {
        match self.counts[cell].load(Relaxed) {
            0 => f64::from_bits(self.middles[cell].load(Relaxed)),
            count => self.sums[cell].load(Relaxed) as f64 / UNITS / f64::from(count),
        }
    }
}

impl Terrain {
    /// The ground of a cell over the ellipsoid, in metres; outside the map, the highest of the map.
    pub fn under(&self, cell: Option<usize>) -> f64 {
        cell.map_or(self.highest, |cell| self.ellipsoid[cell])
    }

    pub fn read(inputs: &Inputs, grid: &Grid) -> Result<Self> {
        let bounds = Bounds::of(grid);
        let geoid = Raster::open(&inputs.geoid.path, &bounds)?;
        let cells = || (0..grid.len()).into_par_iter();
        let centres: Vec<LatLon> = cells()
            .map(|cell| grid.plane.unproject(grid.centre_of(cell)))
            .collect();
        let bins = Bins::new(grid.len());
        // A few tiles at a time, which bounds the memory: one holds 50 MB.
        for tiles in inputs.terrain.chunks(rayon::current_num_threads()) {
            tiles.par_iter().try_for_each(|tile| -> Result<()> {
                bins.add(&Raster::open(&tile.path, &bounds)?, grid, &bounds, &centres);
                Ok(())
            })?;
        }
        let sea: Vec<f64> = cells().map(|cell| bins.height(cell)).collect();
        let ellipsoid: Vec<f64> = cells()
            .map(|cell| sea[cell] + geoid.at(centres[cell]))
            .collect();
        if ellipsoid.iter().any(|height| !height.is_finite()) {
            bail!("the terrain or the geoid has a height that is not a number");
        }
        let over_the_map = (0..grid.len())
            .filter(|&cell| grid.holds(cell))
            .map(|cell| ellipsoid[cell]);
        let highest = over_the_map.fold(f64::MIN, f64::max);
        Ok(Self {
            ellipsoid,
            sea,
            highest,
        })
    }

    /// A ground at 0 m, for the tests.
    #[cfg(test)]
    pub fn flat(grid: &Grid) -> Self {
        Self {
            ellipsoid: vec![0.0; grid.len()],
            sea: vec![0.0; grid.len()],
            highest: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raster_round_the_earth_goes_on_from_its_last_column() {
        // Four columns of 90 degrees from the west of the Earth, two rows.
        let raster = Raster {
            west: -180.0,
            north: 90.0,
            step: (90.0, 180.0),
            columns: 4,
            rows: 2,
            heights: vec![0.0, 10.0, 20.0, 30.0, 100.0, 110.0, 120.0, 130.0],
        };
        let at = |lat, lon| raster.at(LatLon { lat, lon });
        assert_eq!((at(90.0, -90.0), at(90.0, -45.0)), (10.0, 15.0));
        // Between the last column, at 90 degrees, and the first, at 180.
        assert_eq!(at(90.0, 135.0), 15.0);
        assert_eq!(at(0.0, 0.0), 70.0);
    }

    #[test]
    fn only_the_parts_near_the_map_are_read() {
        use tiff::encoder::{TiffEncoder, colortype::Gray32Float};
        // 40 rows and 30 columns, a tenth of a degree apart, by parts of 4 rows.
        let heights: Vec<f32> = (0..1_200).map(|i| i as f32).collect();
        let path = std::env::temp_dir().join(format!("overflight-raster-{}", std::process::id()));
        let mut file = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        let mut image = file.new_image::<Gray32Float>(30, 40).unwrap();
        image.rows_per_strip(4).unwrap();
        let tags = image.encoder();
        let tie: &[f64] = &[0.0, 0.0, 0.0, 10.0, 50.0, 0.0];
        tags.write_tag(Tag::ModelTiepointTag, tie).unwrap();
        let scale: &[f64] = &[0.1, 0.1, 0.0];
        tags.write_tag(Tag::ModelPixelScaleTag, scale).unwrap();
        let keys: &[u16] = &[1, 1, 0, 1, 1025, 0, 1, 2];
        tags.write_tag(Tag::GeoKeyDirectoryTag, keys).unwrap();
        image.write_data(&heights).unwrap();
        let bounds = Bounds {
            centre: LatLon {
                lat: 48.0,
                lon: 11.5,
            },
            lat: 0.25,
            lon: 0.25,
        };
        let raster = Raster::open(&path, &bounds);
        std::fs::remove_file(&path).unwrap();
        let raster = raster.unwrap();
        // The bounds and two steps more go from row 15.5 to row 24.5: from the part that begins at 16 to that at 24.
        for (i, (read, height)) in raster.heights.iter().zip(&heights).enumerate() {
            if (16..28).contains(&(i / 30)) {
                assert_eq!(read, height);
            } else {
                assert!(read.is_nan());
            }
        }
    }

    /// A GeoTIFF whose samples are laid out by tiles, as those of Copernicus, which the encoder does not write.
    struct Tiled {
        name: &'static str,
        columns: usize,
        rows: usize,
        /// The columns and the rows of a tile.
        part: (usize, usize),
        tie: Vec<f64>,
        scale: Vec<f64>,
        key: [u16; 4],
    }

    impl Tiled {
        fn write(&self, height: impl Fn(usize, usize) -> f32) -> std::path::PathBuf {
            let (wide, high) = self.part;
            let mut parts = Vec::new();
            for top in (0..self.rows).step_by(high) {
                for left in (0..self.columns).step_by(wide) {
                    // A tile is whole in the file, even where it goes beyond the raster.
                    let samples =
                        (0..high).flat_map(|i| (0..wide).map(move |j| (top + i, left + j)));
                    let heights = samples.map(|(row, column)| {
                        let within = row < self.rows && column < self.columns;
                        if within { height(row, column) } else { -1.0 }
                    });
                    parts.push(heights.flat_map(f32::to_le_bytes).collect::<Vec<u8>>());
                }
            }
            let doubles = |values: &[f64]| values.iter().flat_map(|x| x.to_le_bytes()).collect();
            let shorts = |values: &[u16]| values.iter().flat_map(|x| x.to_le_bytes()).collect();
            let longs = |values: &[usize]| -> Vec<u8> {
                values
                    .iter()
                    .flat_map(|x| (*x as u32).to_le_bytes())
                    .collect()
            };
            let size = parts[0].len();
            // Each tile after the header, then the directory, then the values too long for it.
            let places: Vec<usize> = (0..parts.len()).map(|i| 8 + i * size).collect();
            let keys = [[1, 1, 0, 1], self.key].concat();
            // The tag, the type (3: short, 4: long, 12: double), the size of one value and the values.
            let fields: Vec<(u16, u16, usize, Vec<u8>)> = vec![
                (256, 4, 4, longs(&[self.columns])),
                (257, 4, 4, longs(&[self.rows])),
                (258, 3, 2, shorts(&[32])),
                (259, 3, 2, shorts(&[1])),
                (262, 3, 2, shorts(&[1])),
                (277, 3, 2, shorts(&[1])),
                (322, 4, 4, longs(&[wide])),
                (323, 4, 4, longs(&[high])),
                (324, 4, 4, longs(&places)),
                (325, 4, 4, longs(&vec![size; parts.len()])),
                (339, 3, 2, shorts(&[3])),
                (33_550, 12, 8, doubles(&self.scale)),
                (33_922, 12, 8, doubles(&self.tie)),
                (34_735, 3, 2, shorts(&keys)),
            ];
            let directory = 8 + parts.len() * size;
            let mut far = directory + 2 + fields.len() * 12 + 4;
            let mut file = [b"II*\0".to_vec(), longs(&[directory]), parts.concat()].concat();
            file.extend((fields.len() as u16).to_le_bytes());
            let mut values = Vec::new();
            for (tag, kind, one, mut value) in fields {
                file.extend([tag.to_le_bytes(), kind.to_le_bytes()].concat());
                file.extend(longs(&[value.len() / one]));
                if value.len() > 4 {
                    file.extend(longs(&[far]));
                    far += value.len();
                    values.extend(value);
                } else {
                    value.resize(4, 0);
                    file.extend(value);
                }
            }
            file.extend([0; 4]);
            file.extend(values);
            let name = format!("overflight-{}-{}", self.name, std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, file).unwrap();
            path
        }
    }

    /// 40 rows and 30 columns, a tenth of a degree apart, by tiles of 16.
    fn tiled(name: &'static str) -> Tiled {
        Tiled {
            name,
            columns: 30,
            rows: 40,
            part: (16, 16),
            tie: vec![0.0, 0.0, 0.0, 10.0, 50.0, 0.0],
            scale: vec![0.1, 0.1],
            key: [1025, 0, 1, 2],
        }
    }

    #[test]
    fn only_the_tiles_near_the_map_are_read_each_at_its_place() {
        let path = tiled("tiles").write(|row, column| (row * 30 + column) as f32);
        // Within the bounds and two steps more: one row of tiles, the last of which is cut, and the columns from `from`.
        for (lat, lon, rows, from) in [
            (48.0, 12.5, 16..32, 16),
            (48.0, 11.7, 16..32, 0),
            (46.3, 12.5, 32..40, 16),
        ] {
            let centre = LatLon { lat, lon };
            let bounds = Bounds {
                centre,
                lat: 0.25,
                lon: 0.25,
            };
            let raster = Raster::open(&path, &bounds).unwrap();
            for (i, read) in raster.heights.iter().enumerate() {
                if rows.contains(&(i / 30)) && i % 30 >= from {
                    assert_eq!(*read, i as f32);
                } else {
                    assert!(read.is_nan(), "{lat} {lon} {i}");
                }
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_raster_laid_out_in_another_way_is_refused() {
        let tie = |tie: &[f64]| Tiled {
            tie: tie.to_vec(),
            ..tiled("refused")
        };
        let key = |key| Tiled {
            key,
            ..tiled("refused")
        };
        let short = Tiled {
            scale: vec![0.1],
            ..tiled("refused")
        };
        for file in [
            tie(&[0.0, 0.0, 0.0, 10.0, 50.0]),
            tie(&[1.0, 0.0, 0.0, 10.0, 50.0, 0.0]),
            tie(&[0.0, 1.0, 0.0, 10.0, 50.0, 0.0]),
            short,
            // The samples are surfaces; then another key has the value 2.
            key([1025, 0, 1, 1]),
            key([1024, 0, 1, 2]),
        ] {
            let path = file.write(|_, _| 0.0);
            let bounds = Bounds::of(&Grid::new(
                LatLon {
                    lat: 48.0,
                    lon: 11.5,
                },
                2,
                1_000,
            ));
            let error = Raster::open(&path, &bounds).err().unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(error.root_cause().to_string(), "not laid out as expected");
        }
    }

    #[test]
    fn a_height_beyond_a_raster_is_that_of_its_edge() {
        // Three columns and two rows, a degree apart, over the line where the longitudes change of sign.
        let raster = Raster {
            west: 179.0,
            north: 10.0,
            step: (1.0, 1.0),
            columns: 3,
            rows: 2,
            heights: vec![0.0, 10.0, 20.0, 100.0, 110.0, 140.0],
        };
        for (lat, lon, height) in [
            (10.0, 179.5, 5.0),
            (9.75, 180.0, 35.0),
            (9.5, -179.5, 70.0),
            (9.0, -179.25, 132.5),
            (12.0, -179.0, 20.0),
            (5.0, 177.5, 100.0),
            (9.0, -170.0, 140.0),
        ] {
            assert_eq!(raster.at(LatLon { lat, lon }), height, "{lat} {lon}");
        }
        // It holds the places up to a step after its last sample, to the south and to the east.
        for (lat, lon, held) in [
            (10.0, 179.0, true),
            (10.1, 179.0, false),
            (8.1, -178.1, true),
            (8.0, 180.0, false),
            (9.0, -178.0, false),
            (9.0, 178.9, false),
        ] {
            assert_eq!(raster.holds(LatLon { lat, lon }), held, "{lat} {lon}");
        }
        // The same samples, closer.
        let raster = Raster {
            step: (0.5, 0.25),
            ..raster
        };
        for (lat, lon, held) in [
            (9.51, -179.51, true),
            (9.49, 179.0, false),
            (10.0, -179.49, false),
        ] {
            assert_eq!(raster.holds(LatLon { lat, lon }), held, "{lat} {lon}");
        }
    }

    #[test]
    fn the_bounds_go_a_little_beyond_every_cell() {
        // To the north, where the furthest to the east is not at the height of the centre, and over the change of sign.
        for (lat, lon) in [(69.0, 11.5), (-45.0, 179.99), (10.0, -179.99)] {
            let grid = Grid::new(LatLon { lat, lon }, 20, 1_000);
            let bounds = Bounds::of(&grid);
            let cell = 2.0 * 1_000.0 / 111_000.0;
            let mut furthest = (0.0_f64, 0.0_f64);
            for at in (0..grid.len()).map(|cell| grid.plane.unproject(grid.centre_of(cell))) {
                let east = (at.lon - bounds.centre.lon).abs();
                let east = east.min(360.0 - east) + cell / at.lat.to_radians().cos();
                furthest.0 = furthest.0.max((at.lat - bounds.centre.lat).abs() + cell);
                furthest.1 = furthest.1.max(east);
            }
            assert!((bounds.lat - furthest.0).abs() < 1e-9, "{lat}");
            assert!((bounds.lon - furthest.1).abs() < 1e-9, "{lat}");
            assert!(bounds.lat < 0.25);
            let north = |more: f64| bounds.centre.lat + bounds.lat + more;
            let west = |more: f64| bounds.centre.lon - bounds.lon - more;
            assert!(bounds.hold_latitude(north(0.09), 0.1));
            assert!(!bounds.hold_latitude(north(0.11), 0.1));
            assert!(bounds.hold_longitude(west(0.09), 0.1));
            assert!(!bounds.hold_longitude(west(0.11), 0.1));
        }
    }

    #[test]
    fn the_ground_is_the_terrain_over_the_geoid() {
        use crate::inputs::Download;
        let at = LatLon {
            lat: 48.5,
            lon: 11.5,
        };
        let grid = Grid::new(at, 2, 1_000);
        // It rises by a metre a row to the south; a column has no height.
        let tile = Tiled {
            columns: 200,
            rows: 200,
            part: (64, 64),
            tie: vec![0.0, 0.0, 0.0, 11.4, 48.6, 0.0],
            scale: vec![0.001, 0.001],
            ..tiled("terrain")
        };
        let tile = tile.write(|row, column| if column == 100 { -32_767.0 } else { row as f32 });
        let read = |undulation: f32| {
            let geoid = tiled("geoid").write(|_, _| undulation);
            let inputs = Inputs {
                days: Default::default(),
                absent: Vec::new(),
                terrain: vec![Download::kept(tile.clone())],
                geoid: Download::kept(geoid.clone()),
                registry: Download::kept(Default::default()),
                stations: Vec::new(),
            };
            let terrain = Terrain::read(&inputs, &grid);
            std::fs::remove_file(geoid).unwrap();
            terrain
        };
        let terrain = read(47.0).unwrap();
        let mut highest = f64::MIN;
        for cell in (0..grid.len()).filter(|cell| grid.holds(*cell)) {
            let lat = grid.plane.unproject(grid.centre_of(cell)).lat;
            assert!((terrain.sea[cell] - (48.6 - lat) * 1_000.0).abs() < 1.0);
            assert_eq!(terrain.ellipsoid[cell], terrain.sea[cell] + 47.0);
            assert_eq!(terrain.under(Some(cell)), terrain.ellipsoid[cell]);
            highest = highest.max(terrain.ellipsoid[cell]);
        }
        assert_eq!(terrain.under(None), highest);
        let error = read(f32::NAN).err().unwrap().to_string();
        std::fs::remove_file(&tile).unwrap();
        assert!(error.ends_with("a height that is not a number"), "{error}");
    }

    #[test]
    fn a_cell_takes_the_mean_of_its_samples_or_the_height_at_its_centre() {
        let munich = LatLon {
            lat: 48.5,
            lon: 11.5,
        };
        // A sample each 0.001 degree, some 110 by 70 m, that rises by a metre a row to the south.
        let tile = Raster {
            west: 11.0,
            north: 49.0,
            step: (0.001, 0.001),
            columns: 1000,
            rows: 1000,
            heights: (0..1_000_000).map(|i| (i / 1000) as f32).collect(),
        };
        for side in [1_000, 20] {
            let grid = Grid::new(munich, 2, side);
            let cells = 0..grid.len();
            let centres: Vec<_> = cells
                .clone()
                .map(|cell| grid.plane.unproject(grid.centre_of(cell)))
                .collect();
            let bins = Bins::new(grid.len());
            bins.add(&tile, &grid, &Bounds::of(&grid), &centres);
            for cell in cells.filter(|cell| grid.holds(*cell)) {
                let expected = (49.0 - centres[cell].lat) * 1000.0;
                assert!((bins.height(cell) - expected).abs() < 1.0, "{side} {cell}");
            }
        }
    }

    #[test]
    fn every_sample_goes_into_the_cell_it_is_in() {
        // The samples of the tiles are 1 second apart to the north; to the east, more towards the poles.
        for (lat, seconds) in [
            (0.1, 1.0),
            (-33.9, 1.0),
            (49.9, 1.0),
            (59.9, 1.5),
            (69.9, 2.0),
            (79.9, 3.0),
            (80.1, 5.0),
            (83.9, 5.0),
        ] {
            let at = LatLon { lat, lon: 11.9 };
            let step = (seconds / 3600.0, 1.0 / 3600.0);
            // As wide as a true one. Its last block, which is not whole, is on the map; so are two blocks and more without
            // a height.
            let (columns, rows) = (3_600, 100);
            let height = |i: usize| match i % columns {
                3_480..3_560 => MISSING,
                _ => (i % 977) as f32,
            };
            let tile = Raster {
                west: at.lon - 3_590.0 * step.0,
                north: at.lat + 50.0 * step.1,
                step,
                columns,
                rows,
                heights: (0..columns * rows).map(height).collect(),
            };
            for side in [20, 100, 1_000] {
                let grid = Grid::new(at, 4, side);
                let bins = Bins::new(grid.len());
                bins.add(&tile, &grid, &Bounds::of(&grid), &[]);
                let mut expected = vec![(0, 0); grid.len()];
                let samples = tile.heights.iter().enumerate();
                for (i, height) in samples.filter(|(_, height)| **height != MISSING) {
                    let at = tile.position(i / columns, i % columns);
                    if let Some(cell) = grid.cell_at(grid.plane.project(at)) {
                        expected[cell].0 += 1;
                        expected[cell].1 += (f64::from(*height) * UNITS) as i64;
                    }
                }
                let sums = bins.sums.iter().map(|sum| sum.load(Relaxed));
                let counts = bins.counts.iter().map(|count| count.load(Relaxed));
                assert!(counts.clone().sum::<u32>() > 5_000);
                assert!(counts.zip(sums).eq(expected), "{lat} {side}");
            }
        }
    }
}
