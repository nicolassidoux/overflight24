//! The cells of the map: squares of a UTM plane, whose edges are whole multiples of their side.

use std::ops::Range;

use libm::{asinh, atan2, atanh, cos, cosh, hypot, sin, sinh, tan};

use crate::place::LatLon;

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const K0: f64 = 0.9996;
const FALSE_EASTING: f64 = 500_000.0;
const METRES_PER_DEGREE: f64 = 111_132.95;
/// The Krüger series (Karney 2011, eq. 35): the line j holds the coefficients of n^j, n^(j+1)...
const ALPHA: [[f64; 6]; 6] = [
    [
        1.0 / 2.0,
        -2.0 / 3.0,
        5.0 / 16.0,
        41.0 / 180.0,
        -127.0 / 288.0,
        7_891.0 / 37_800.0,
    ],
    [
        13.0 / 48.0,
        -3.0 / 5.0,
        557.0 / 1_440.0,
        281.0 / 630.0,
        -1_983_433.0 / 1_935_360.0,
        0.0,
    ],
    [
        61.0 / 240.0,
        -103.0 / 140.0,
        15_061.0 / 26_880.0,
        167_603.0 / 181_440.0,
        0.0,
        0.0,
    ],
    [
        49_561.0 / 161_280.0,
        -179.0 / 168.0,
        6_601_661.0 / 7_257_600.0,
        0.0,
        0.0,
        0.0,
    ],
    [
        34_729.0 / 80_640.0,
        -3_418_889.0 / 1_995_840.0,
        0.0,
        0.0,
        0.0,
        0.0,
    ],
    [212_378_941.0 / 319_334_400.0, 0.0, 0.0, 0.0, 0.0, 0.0],
];

/// A point of the plane, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub east: f64,
    pub north: f64,
}

/// The plane of a UTM zone, on one side of the equator.
#[derive(Clone, Debug)]
pub struct Plane {
    pub south: bool,
    /// Its central meridian, in degrees.
    meridian: f64,
    eccentricity: f64,
    radius: f64,
    alpha: [f64; 6],
}

impl Plane {
    /// The official zone of a place, with the exceptions of Norway and Svalbard.
    pub fn of(at: LatLon) -> Self {
        let zone = match (at.lat, at.lon) {
            (56.0..64.0, 3.0..12.0) => 32,
            (72.0..=84.0, 0.0..9.0) => 31,
            (72.0..=84.0, 9.0..21.0) => 33,
            (72.0..=84.0, 21.0..33.0) => 35,
            (72.0..=84.0, 33.0..42.0) => 37,
            (_, lon) => ((lon + 180.0) / 6.0).floor() as u8 + 1,
        };
        let n = F / (2.0 - F);
        let mut power = 1.0;
        let alpha = ALPHA.map(|line| {
            power *= n;
            power * line.iter().rev().fold(0.0, |sum, c| sum * n + c)
        });
        let n2 = n * n;
        Self {
            south: at.lat < 0.0,
            meridian: 6.0 * f64::from(zone) - 183.0,
            eccentricity: (F * (2.0 - F)).sqrt(),
            radius: K0 * A / (1.0 + n) * (1.0 + n2 / 4.0 + n2 * n2 / 64.0 + n2 * n2 * n2 / 256.0),
            alpha,
        }
    }

    /// What the page projects with: the same series.
    pub fn series(&self) -> serde_json::Value {
        serde_json::json!({
            "meridian": self.meridian, "eccentricity": self.eccentricity, "radius": self.radius,
            "alpha": self.alpha, "north": self.false_northing(),
        })
    }

    fn false_northing(&self) -> f64 {
        if self.south { 10_000_000.0 } else { 0.0 }
    }

    /// Where a position falls, to the millimetre, so that no decision depends on the last bits.
    pub fn project(&self, at: LatLon) -> Point {
        let exact = self.project_exactly(at);
        let rounded = |metres: f64| (metres * 1000.0).round() / 1000.0;
        Point {
            east: rounded(exact.east),
            north: rounded(exact.north),
        }
    }

    fn project_exactly(&self, at: LatLon) -> Point {
        let tau = tan(at.lat.to_radians());
        let lambda = ((at.lon - self.meridian + 180.0).rem_euclid(360.0) - 180.0).to_radians();
        let sigma = sinh(self.eccentricity * atanh(self.eccentricity * tau / hypot(tau, 1.0)));
        let tau = tau * hypot(sigma, 1.0) - sigma * hypot(tau, 1.0);
        let (xi, eta) = (
            atan2(tau, cos(lambda)),
            asinh(sin(lambda) / hypot(tau, cos(lambda))),
        );
        // The sum of alpha_j sin(j w), where w = 2 xi + 2 i eta, by the recurrence of Clenshaw: only w needs the functions.
        let (sine, cosine) = (sin(2.0 * xi), cos(2.0 * xi));
        let (sine_h, cosine_h) = (sinh(2.0 * eta), cosh(2.0 * eta));
        let times = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        let twice_cosine = (2.0 * cosine * cosine_h, -2.0 * sine * sine_h);
        let (mut sum, mut before) = ((0.0, 0.0), (0.0, 0.0));
        for alpha in self.alpha.iter().rev() {
            let next = times(twice_cosine, sum);
            (sum, before) = ((alpha + next.0 - before.0, next.1 - before.1), sum);
        }
        let series = times((sine * cosine_h, cosine * sine_h), sum);
        let (north, east) = (xi + series.0, eta + series.1);
        Point {
            east: FALSE_EASTING + self.radius * east,
            north: self.false_northing() + self.radius * north,
        }
    }

    /// The position of a point, by successive corrections, to a tenth of a millimetre.
    pub fn unproject(&self, point: Point) -> LatLon {
        let mut lat = (point.north - self.false_northing()) / METRES_PER_DEGREE;
        let mut lon = self.meridian;
        for _ in 0..40 {
            let found = self.project_exactly(LatLon { lat, lon });
            let (east, north) = (point.east - found.east, point.north - found.north);
            if hypot(east, north) < 1e-4 {
                break;
            }
            // The plane is turned from the north by the convergence of the meridians.
            let turn =
                ((lon - self.meridian).to_radians() * sin(lat.to_radians())).clamp(-1.0, 1.0);
            let (true_east, true_north) = (
                east * cos(turn) + north * sin(turn),
                north * cos(turn) - east * sin(turn),
            );
            lat = (lat + true_north / METRES_PER_DEGREE).clamp(-89.9, 89.9);
            lon += true_east / (METRES_PER_DEGREE * cos(lat.to_radians()));
        }
        LatLon {
            lat,
            lon: (lon + 180.0).rem_euclid(360.0) - 180.0,
        }
    }
}

/// The cells of the map, numbered by rows from the south-west. Those of the map have their centre within its radius.
pub struct Grid {
    pub plane: Plane,
    pub centre: Point,
    pub radius: f64,
    /// The side of a cell, in metres.
    pub side: f64,
    /// The south-west corner of the first cell.
    pub origin: Point,
    pub columns: usize,
    pub rows: usize,
    /// The columns of the cells of the map, by row.
    spans: Vec<Range<usize>>,
}

impl Grid {
    pub fn new(at: LatLon, radius_km: u32, side_m: u32) -> Self {
        let plane = Plane::of(at);
        let centre = plane.project(at);
        let (radius, side) = (f64::from(radius_km) * 1000.0, f64::from(side_m));
        let edge = |x: f64| (x / side).floor() * side;
        let origin = Point {
            east: edge(centre.east - radius),
            north: edge(centre.north - radius),
        };
        let count = |middle: f64, origin: f64| ((middle + radius - origin) / side).ceil() as usize;
        let (columns, rows) = (
            count(centre.east, origin.east),
            count(centre.north, origin.north),
        );
        let mut grid = Self {
            plane,
            centre,
            radius,
            side,
            origin,
            columns,
            rows,
            spans: Vec::new(),
        };
        let span = |row: usize| {
            let mut held = (0..columns).filter(|column| grid.holds(row * columns + column));
            let first = held.next();
            let last = held.next_back().or(first);
            first
                .zip(last)
                .map_or(0..0, |(first, last)| first..last + 1)
        };
        grid.spans = (0..rows).map(span).collect();
        grid
    }

    pub fn len(&self) -> usize {
        self.columns * self.rows
    }

    pub fn centre_of(&self, cell: usize) -> Point {
        self.centre_at(cell / self.columns, cell % self.columns)
    }

    pub fn centre_at(&self, row: usize, column: usize) -> Point {
        let middle = |origin: f64, index: usize| origin + (index as f64 + 0.5) * self.side;
        Point {
            east: middle(self.origin.east, column),
            north: middle(self.origin.north, row),
        }
    }

    /// The columns of the cells of the map in a row.
    pub fn columns_of(&self, row: usize) -> Range<usize> {
        self.spans[row].clone()
    }

    pub fn holds(&self, cell: usize) -> bool {
        self.centre.distance(self.centre_of(cell)) <= self.radius
    }

    /// How far a point is from the nearest line between two rows or two columns, in metres.
    pub fn to_edge(&self, point: Point) -> f64 {
        let to_line = |metres: f64| {
            let within = metres - (metres / self.side).floor() * self.side;
            within.min(self.side - within)
        };
        to_line(point.east - self.origin.east).min(to_line(point.north - self.origin.north))
    }

    /// The cell of the map that holds a point.
    pub fn cell_at(&self, point: Point) -> Option<usize> {
        let index = |x: f64, origin: f64, count: usize| {
            let index = ((x - origin) / self.side).floor();
            (index >= 0.0 && index < count as f64).then_some(index as usize)
        };
        let column = index(point.east, self.origin.east, self.columns)?;
        let row = index(point.north, self.origin.north, self.rows)?;
        let is_held = self.spans[row].contains(&column);
        is_held.then_some(row * self.columns + column)
    }
}

impl Point {
    /// The point so many metres away along a direction, given by its shares to the east and to the north.
    pub fn moved(self, (east, north): (f64, f64), metres: f64) -> Self {
        Self {
            east: self.east + east * metres,
            north: self.north + north * metres,
        }
    }

    pub fn distance(self, other: Self) -> f64 {
        hypot(self.east - other.east, self.north - other.north)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUNICH: LatLon = LatLon {
        lat: 48.353802,
        lon: 11.7861,
    };

    #[test]
    fn a_position_and_its_point_go_both_ways() {
        // The intersection of the equator and of a central meridian is known without a computation.
        let origin =
            Plane::of(LatLon { lat: 0.0, lon: 9.0 }).project(LatLon { lat: 0.0, lon: 9.0 });
        assert_eq!(
            origin,
            Point {
                east: 500_000.0,
                north: 0.0
            }
        );
        for (lat, lon) in [
            (48.35, 11.79),
            (-33.9, 151.2),
            (-0.5, -179.99),
            (78.2, 15.5),
            (60.3, 5.2),
            (83.9, -30.0),
        ] {
            let plane = Plane::of(LatLon { lat, lon });
            for (up, right) in [(0.0, 0.0), (1.0, 2.0), (-1.0, -2.0)] {
                let at = LatLon {
                    lat: (lat + up).min(84.0),
                    lon: (lon + right + 180.0f64).rem_euclid(360.0) - 180.0,
                };
                let back = plane.unproject(plane.project(at));
                assert!((-180.0..180.0).contains(&back.lon), "{back:?}");
                assert!((back.lat - at.lat).abs() < 1e-7, "{at:?} {back:?}");
                assert!(
                    ((back.lon - at.lon + 180.0).rem_euclid(360.0) - 180.0).abs() < 1e-7,
                    "{at:?} {back:?}"
                );
            }
        }
    }

    #[test]
    fn the_zones_follow_their_exceptions() {
        let zone = |lat, lon| (Plane::of(LatLon { lat, lon }).meridian + 183.0) / 6.0;
        assert_eq!(
            (
                zone(48.35, 11.79),
                zone(60.3, 5.2),
                zone(55.9, 5.2),
                zone(78.2, 15.5)
            ),
            (32.0, 32.0, 31.0, 33.0)
        );
        assert_eq!((zone(0.0, -180.0), zone(0.0, 179.9)), (1.0, 60.0));
    }

    #[test]
    fn a_projection_known_from_elsewhere() {
        // pyproj, EPSG:4326 to EPSG:32632.
        let point = Plane::of(MUNICH).project(MUNICH);
        assert!(
            point.distance(Point {
                east: 706_396.099,
                north: 5_359_376.354
            }) < 0.002,
            "{point:?}"
        );
    }

    #[test]
    fn the_cells_cover_the_disc() {
        let grid = Grid::new(MUNICH, 100, 1000);
        let count = (0..grid.len()).filter(|&cell| grid.holds(cell)).count() as f64;
        assert!(
            (count / (std::f64::consts::PI * 100.0 * 100.0) - 1.0).abs() < 0.002,
            "{count}"
        );
        for cell in [0, 1, 20_100, grid.len() - 1] {
            assert_eq!(
                grid.cell_at(grid.centre_of(cell)),
                grid.holds(cell).then_some(cell)
            );
        }
        assert_eq!(grid.origin.east % 1000.0, 0.0);
        assert_eq!(
            grid.cell_at(Point {
                east: grid.centre.east + 101_000.0,
                ..grid.centre
            }),
            None
        );
    }

    #[test]
    fn the_nearest_edge_of_a_cell_is_on_any_of_its_four_sides() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(at, 2, 100);
        for (east, north, expected) in [
            (3.0, 40.0, 3.0),
            (98.0, 40.0, 2.0),
            (40.0, 1.0, 1.0),
            (40.0, 96.0, 4.0),
            (50.0, 50.0, 50.0),
            // Off the map.
            (-205.0, 40.0, 5.0),
        ] {
            let point = grid.origin.moved((1.0, 0.0), east).moved((0.0, 1.0), north);
            assert!((grid.to_edge(point) - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn the_series_has_its_published_values() {
        // Those of the ellipsoid WGS 84, by the formula of Karney (2011), computed apart from the program.
        let plane = Plane::of(MUNICH);
        for (found, expected) in plane.alpha.iter().zip([
            8.377_318_206_244_7e-4,
            7.608_527_773_572_3e-7,
            1.197_645_503_329_5e-9,
            2.429_170_607_201_4e-12,
            5.711_757_677_865_8e-15,
            1.491_117_731_258_4e-17,
        ]) {
            assert!((found / expected - 1.0).abs() < 1e-12, "{found}");
        }
        assert!((plane.radius / K0 - 6_367_449.145_823_415).abs() < 1e-6);
    }

    #[test]
    fn projections_far_from_the_meridian_and_in_the_south() {
        // pyproj, from EPSG:4326 to EPSG:32756, 32632 and 32633.
        for (zone_of, at, east, north) in [
            ((-33.9, 151.2), (-33.9, 151.2), 333_568.941, 6_247_473.337),
            ((48.35, 11.0), (48.35, 6.1), 285_150.942, 5_359_266.912),
            ((78.2, 15.5), (78.2, 20.9), 634_470.789, 8_687_473.561),
        ] {
            let place = |(lat, lon)| LatLon { lat, lon };
            let point = Plane::of(place(zone_of)).project(place(at));
            assert!(
                point.distance(Point { east, north }) < 0.002,
                "{at:?} {point:?}"
            );
        }
    }

    #[test]
    fn every_term_of_the_series_counts_far_from_the_meridian() {
        // pyproj, from EPSG:4326 to EPSG:32632, 11 degrees from its meridian.
        let point = Plane::of(MUNICH).project_exactly(LatLon {
            lat: 40.0,
            lon: 20.0,
        });
        let expected = Point {
            east: 1_439_944.673585,
            north: 4_486_147.723401,
        };
        assert!(point.distance(expected) < 1e-5, "{point:?}");
    }

    #[test]
    fn the_page_is_given_the_plane_whole() {
        let plane = Plane::of(LatLon {
            lat: -33.9,
            lon: 151.2,
        });
        assert_eq!(
            plane.series(),
            serde_json::json!({
                "meridian": 153.0, "eccentricity": plane.eccentricity, "radius": plane.radius,
                "alpha": plane.alpha, "north": 1e7,
            })
        );
    }
}
