//! The sound of every flight added into the maps (`docs/METHOD.md`, section 9).

mod fast;
mod gpu;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use rayon::prelude::*;

use crate::air::Weather;
use crate::anp::{Aircraft, Curve, Phase};
use crate::grid::{Grid, Point};
use crate::maps::energy_map;
use crate::noise::{Row, Source, absorption, added};
use crate::path::Segment;
use crate::progress::Progress;
use crate::terrain::Terrain;
use crate::time::Hour;
use crate::zone::Part;
use fast::{Sums, Tier};
pub use gpu::need;

/// A segment is heard no further, along the ground, in metres.
const REACH_M: f64 = 30_000.0;
/// The cells are heard by groups of this many, as the processor computes them.
const GROUP: usize = 8;
/// The level falls and rises by more than this between two passes, in dB.
const SEPARATION: f32 = 10.0;
/// A pass no louder is left out, in dB(A).
const FAINTEST: f32 = 30.0;
/// The passes are counted from these levels, in dB(A).
pub const LEVELS: [f32; 5] = [50.0, 55.0, 60.0, 65.0, 70.0];

/// An hour of the computation: its weather, and the maps its sound goes into.
pub struct HourOf {
    weather: Weather,
    absorption: [f64; 24],
    energy_map: usize,
    pass_map: usize,
}

impl HourOf {
    pub fn new(weather: Weather, energy_map: usize, pass_map: usize) -> Self {
        Self {
            weather,
            absorption: absorption(&weather),
            energy_map,
            pass_map,
        }
    }
}

/// What the air adds to a level, in dB, by elevation.
fn gain(weather: &Weather) -> impl Fn(f64) -> f32 {
    let gain = weather.impedance_gain();
    move |elevation| gain(elevation) as f32
}

/// The maps, all filled at once by every thread. They hold whole numbers, whose sum is the same in any order.
pub struct Exposure<'a> {
    grid: &'a Grid,
    cells: Lattice,
    terrain: &'a Terrain,
    hours: &'a BTreeMap<Hour, HourOf>,
    /// The altitude of the ground of each cell, in metres, with a group more at the end.
    grounds: Vec<f32>,
    /// By map, then by cell: the energy, relative to that of 0 dB(A) during a second.
    energies: Vec<AtomicU64>,
    /// By map, by cell, then by level.
    passes: Vec<AtomicU32>,
    /// The blocks of the fast computation, the widest first; none for the exact one.
    tiers: Vec<Tier>,
    /// What the air of an hour adds to a level, shared by the threads that are at this hour.
    gains: Mutex<BTreeMap<Hour, Weak<Gains>>>,
}

/// What a thread needs to walk a flight over the map, by cell.
pub struct Walk {
    /// Whether a pass of the flight is heard; always so in the fast computation.
    heard: Vec<bool>,
    /// The highest level of the current pass, the lowest since, and the map of the passes that the highest is of.
    highest: Vec<f32>,
    lowest: Vec<f32>,
    pass_map: Vec<u32>,
    /// The maps the flight adds energy to, and the energies of the current pass for each.
    maps: Vec<usize>,
    energies: Vec<Vec<f32>>,
    /// What the air adds to a level, in dB, in the hours of the flight.
    gains: Vec<(Hour, Arc<Gains>)>,
}

/// What the air of an hour adds to a level, in dB. A row is computed by the first thread that needs it, for all: none
/// waits for a whole map.
struct Gains {
    weather: Weather,
    /// By row, then by column, with a group more at the end.
    cells: Vec<OnceLock<Vec<f32>>>,
    /// The most it adds.
    most: f64,
    /// By tier, by row of corners, then by ground.
    corners: Vec<Vec<OnceLock<[Vec<f32>; 3]>>>,
}

/// The current passes at cells side by side, as in `Walk`.
struct Current<'a> {
    heard: &'a [bool],
    highest: &'a mut [f32],
    lowest: &'a mut [f32],
    pass_map: &'a mut [u32],
    energies: &'a mut [f32],
}

impl Current<'_> {
    /// Adds what is heard of a segment, unless another pass begins at one of the cells: then adds nothing, and tells it by
    /// `false`.
    fn add(self, levels: &[f32], energies: &[f32], pass_map: u32) -> bool {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has these instructions.
            return unsafe { self.add_by_eight(levels, energies, pass_map) };
        }
        self.add_all(levels, energies, pass_map)
    }

    /// The same operations, eight cells at once: the same bits.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn add_by_eight(self, levels: &[f32], energies: &[f32], pass_map: u32) -> bool {
        self.add_all(levels, energies, pass_map)
    }

    #[inline(always)]
    fn add_all(self, levels: &[f32], energies: &[f32], pass_map: u32) -> bool {
        // Checked once, not at each cell.
        let count = levels.len();
        let (heard, energies) = (&self.heard[..count], &energies[..count]);
        let (highest, lowest) = (&mut self.highest[..count], &mut self.lowest[..count]);
        let (maps, sums) = (&mut self.pass_map[..count], &mut self.energies[..count]);
        let mut begins = false;
        for i in 0..count {
            // Without stopping at the first one, which would branch.
            begins |= is_another(highest[i], lowest[i], levels[i]);
        }
        if begins {
            return false;
        }
        for i in 0..count {
            let level = if heard[i] {
                levels[i]
            } else {
                f32::NEG_INFINITY
            };
            sums[i] += if heard[i] { energies[i] } else { 0.0 };
            let is_highest = level > highest[i];
            let least = if level < lowest[i] { level } else { lowest[i] };
            lowest[i] = if is_highest { level } else { least };
            highest[i] = if is_highest { level } else { highest[i] };
            maps[i] = if is_highest { pass_map } else { maps[i] };
        }
        true
    }
}

/// What the air adds to the tables of an aircraft in an hour, for a departure and for an approach.
struct AirOf<'a> {
    hour: Hour,
    of: &'a HourOf,
    by_phase: [Curve; 2],
}

/// A segment that makes sound: where its energy goes among those of the walk, the gains of its hour there, and the map of
/// its passes.
struct Emitter<'a> {
    segment: &'a Segment,
    source: Source,
    slot: usize,
    gains: usize,
    pass_map: u32,
}

/// Squares side by side: the cells, or blocks of them.
struct Lattice {
    origin: Point,
    side: f64,
    columns: usize,
    rows: usize,
}

/// A pass heard at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    /// Its highest level, in dB(A), when and from how far, in metres.
    pub level: f32,
    pub ms: i64,
    pub distance: f64,
    pub phase: Phase,
    /// Its energy, relative to that of 0 dB(A) during a second.
    pub energy: f64,
}

/// Whether a level begins another pass, after the highest of the current one and the lowest since.
fn is_another(highest: f32, lowest: f32, level: f32) -> bool {
    highest - lowest > SEPARATION && level - lowest > SEPARATION
}

/// The sources of the segments. Those of an hour left out have none.
fn sources_of<'a, 'b>(
    aircraft: &'a Aircraft,
    segments: &'b [Segment],
    airs: &'a [AirOf<'a>],
) -> impl Iterator<Item = (&'b Segment, &'a AirOf<'a>, Source)> {
    segments.iter().filter_map(move |segment| {
        let air = airs.iter().find(|air| air.hour == segment.hour())?;
        let curves = segment
            .emissions
            .map(|end| &air.by_phase[end.level.phase as usize]);
        Some((segment, air, Source::new(segment, aircraft, curves)))
    })
}

/// Values by cell, with a group of zeros at the end, for the last group to be whole wherever it begins.
fn grouped(values: impl Iterator<Item = f32>) -> Vec<f32> {
    values.chain([0.0; GROUP]).collect()
}

fn unset<T>(count: usize) -> Vec<OnceLock<T>> {
    (0..count).map(|_| OnceLock::new()).collect()
}

/// The cells from the first wanted one to the last.
fn narrowed(mut cells: Range<usize>, is_wanted: impl Fn(usize) -> bool) -> Option<Range<usize>> {
    let first = cells.find(|cell| is_wanted(*cell))?;
    let last = cells.rfind(|cell| is_wanted(*cell)).unwrap_or(first);
    Some(first..last + 1)
}

impl Lattice {
    /// The rows where a square may have its centre within a distance of a segment along the ground, in metres.
    fn rows(&self, segment: &Segment, reach: f64) -> Range<usize> {
        let [a, b] = segment.places.map(|place| place.at.north);
        let row = |north: f64| (north - self.origin.north) / self.side - 0.5;
        let first = row(a.min(b) - reach).ceil().max(0.0) as usize;
        let end = (row(a.max(b) + reach).floor() + 1.0).max(0.0) as usize;
        first..end.min(self.rows)
    }

    /// The columns where it has, by row.
    fn columns(&self, segment: &Segment, reach: f64) -> impl Fn(usize) -> Range<usize> {
        let [a, b] = segment.places.map(|place| place.at);
        let (dx, dy) = (b.east - a.east, b.north - a.north);
        let length = libm::hypot(dx, dy);
        // A row is found by products only, much faster than quotients.
        let (per_dy, per_side) = (1.0 / dy, 1.0 / self.side);
        // The furthest point within reach on each side is seen from the point of the segment where a tangent parallel to it
        // touches, or from an end.
        let touch = |side: f64| -side * dx * dy.signum() / length * reach;
        let (west_touch, east_touch) = (touch(-1.0), touch(1.0));
        move |row| {
            let north = self.origin.north + (row as f64 + 0.5) * self.side;
            let edge = |side: f64, touch: f64| {
                let along = if dy == 0.0 {
                    f64::from(u8::from(dx * side > 0.0))
                } else {
                    ((north - a.north - touch) * per_dy).clamp(0.0, 1.0)
                };
                let across = north - (a.north + along * dy);
                let left = reach * reach - across * across;
                (left >= 0.0).then(|| a.east + along * dx + side * left.sqrt())
            };
            let (Some(west), Some(east)) = (edge(-1.0, west_touch), edge(1.0, east_touch)) else {
                return 0..0;
            };
            let column = |east: f64| (east - self.origin.east) * per_side - 0.5;
            // The whole number above or at the first, and that above the last. A conversion cuts what is under one, and gives
            // 0 under 0: unlike `ceil` and `floor`, it calls no function.
            let (west, east) = (column(west), column(east));
            let first = west as usize + usize::from((west as usize as f64) < west);
            let end = if east < 0.0 { 0 } else { east as usize + 1 };
            first..end.min(self.columns)
        }
    }
}

/// The place, among the maps of a flight, of one that its energy goes into.
fn slot(maps: &mut Vec<usize>, map: usize) -> usize {
    maps.iter().position(|m| *m == map).unwrap_or_else(|| {
        maps.push(map);
        maps.len() - 1
    })
}

impl<'a> Exposure<'a> {
    pub fn new(
        grid: &'a Grid,
        terrain: &'a Terrain,
        hours: &'a BTreeMap<Hour, HourOf>,
        sets: usize,
        is_fast: bool,
    ) -> Self {
        let zeros = |maps: usize| (0..maps * grid.len()).into_par_iter();
        Self {
            grid,
            terrain,
            hours,
            grounds: grouped(terrain.ellipsoid.iter().map(|ground| *ground as f32)),
            energies: zeros(energy_map(sets, Part::Day))
                .map(|_| AtomicU64::new(0))
                .collect(),
            passes: zeros(sets * LEVELS.len())
                .map(|_| AtomicU32::new(0))
                .collect(),
            cells: Lattice {
                origin: grid.origin,
                side: grid.side,
                columns: grid.columns,
                rows: grid.rows,
            },
            tiers: if is_fast {
                fast::tiers(grid, terrain)
            } else {
                Vec::new()
            },
            gains: Mutex::default(),
        }
    }

    pub fn energy(&self, map: usize, cell: usize) -> f64 {
        self.energies[map * self.grid.len() + cell].load(Relaxed) as f64
    }

    pub fn passes(&self, map: usize, cell: usize, level: usize) -> u32 {
        self.passes[(map * self.grid.len() + cell) * LEVELS.len() + level].load(Relaxed)
    }

    /// Adds flights, given by their number in the order of time, on every thread: each takes the next one.
    pub fn add_all(
        &self,
        flights: usize,
        progress: &Progress,
        segments: impl Fn(usize) -> Option<(&'a Aircraft, Vec<Segment>)> + Sync,
    ) {
        let next = AtomicUsize::new(0);
        rayon::broadcast(|_| {
            // The fast computation follows the passes at every cell near a segment.
            let mut walk = Walk::new(self.grid.len(), !self.tiers.is_empty());
            let mut fast = self.tiers.first().map(|widest| {
                let blocks = widest.blocks.columns * widest.blocks.rows;
                (Walk::new(blocks, true), Sums::new(self))
            });
            loop {
                let flight = next.fetch_add(1, Relaxed);
                if flight >= flights {
                    break;
                }
                progress.tell(flight as f64 / flights as f64);
                if let Some((aircraft, segments)) = segments(flight) {
                    match &mut fast {
                        Some((blocks, sums)) => {
                            self.add_fast(&mut walk, blocks, sums, aircraft, &segments);
                        }
                        None => self.add(&mut walk, aircraft, &segments),
                    }
                }
            }
        });
    }

    /// Makes the walk ready for a flight, and gives its segments that make sound.
    fn start<'b>(
        &self,
        walk: &mut Walk,
        aircraft: &Aircraft,
        segments: &'b [Segment],
    ) -> Vec<Emitter<'b>> {
        // The flights come in the order of time: an hour before this one hardly comes back.
        let first_hour = segments.first().map(Segment::hour);
        walk.gains.retain(|(hour, _)| Some(*hour) >= first_hour);
        walk.maps.clear();
        let emitters = self.emitters(&mut walk.maps, &mut walk.gains, aircraft, segments);
        while walk.energies.len() < walk.maps.len() {
            walk.energies.push(vec![0.0; self.grid.len()]);
        }
        emitters
    }

    /// The segments of a flight that make sound. The maps they add energy to and the gains of their hours are added to those
    /// known.
    fn emitters<'b>(
        &self,
        maps: &mut Vec<usize>,
        gains: &mut Vec<(Hour, Arc<Gains>)>,
        aircraft: &Aircraft,
        segments: &'b [Segment],
    ) -> Vec<Emitter<'b>> {
        let airs = self.airs(aircraft, segments);
        let mut emitters = Vec::with_capacity(segments.len());
        for (segment, air, source) in sources_of(aircraft, segments, &airs) {
            emitters.push(Emitter {
                segment,
                source,
                slot: slot(maps, air.of.energy_map),
                gains: self.gains(gains, air),
                pass_map: air.of.pass_map as u32,
            });
        }
        emitters
    }

    fn add(&self, walk: &mut Walk, aircraft: &Aircraft, segments: &[Segment]) {
        let emitters = self.start(walk, aircraft, segments);
        let (mut first, mut end) = (self.grid.rows, 0);
        let mut levels = vec![0.0; self.grid.columns + GROUP];
        let mut energies = vec![0.0; self.grid.columns + GROUP];
        for emitter in &emitters {
            let Emitter {
                segment, source, ..
            } = emitter;
            let rows = self.cells.rows(segment, REACH_M);
            (first, end) = (first.min(rows.start), end.max(rows.end));
            let gains = &walk.gains[emitter.gains].1;
            let Some(reach) = self.reach(emitter, gains, f64::from(FAINTEST)) else {
                continue;
            };
            let near = self.cells(segment, reach);
            for row in self.cells.rows(segment, reach) {
                let cells = near(row);
                let Some(cells) = narrowed(cells, |cell| !walk.heard[cell]) else {
                    continue;
                };
                let row = self.row(segment, cells.clone(), gains);
                let levels = &mut levels[..cells.len().next_multiple_of(GROUP)];
                source.hear::<false>(&row, levels, &mut []);
                for (heard, level) in walk.heard[cells].iter_mut().zip(levels) {
                    *heard |= *level >= FAINTEST;
                }
            }
        }
        // By row, from the first cell where a pass is heard to the last.
        let mut heard = vec![0..0; self.grid.rows];
        for (row, heard) in heard.iter_mut().enumerate().take(end).skip(first) {
            let columns = self.grid.columns_of(row);
            let before = row * self.grid.columns;
            let cells = before + columns.start..before + columns.end;
            *heard = narrowed(cells, |cell| walk.heard[cell]).unwrap_or(0..0);
        }
        for emitter in &emitters {
            let segment = emitter.segment;
            let near = self.cells(segment, REACH_M);
            for row in self.cells.rows(segment, REACH_M) {
                if heard[row].is_empty() {
                    continue;
                }
                let cells = near(row);
                let cells = cells.start.max(heard[row].start)..cells.end.min(heard[row].end);
                let Some(cells) = narrowed(cells, |cell| walk.heard[cell]) else {
                    continue;
                };
                let row = self.row(segment, cells.clone(), &walk.gains[emitter.gains].1);
                let levels = &mut levels[..cells.len().next_multiple_of(GROUP)];
                emitter.source.hear::<true>(&row, levels, &mut energies);
                let end = |walk: &mut Walk, cell| self.end_pass(walk, cell);
                walk.follow(cells, emitter, levels, &energies, end);
            }
        }
        for row in first..end {
            for column in self.grid.columns_of(row) {
                let cell = row * self.grid.columns + column;
                if std::mem::take(&mut walk.heard[cell]) {
                    self.end_pass(walk, cell);
                }
            }
        }
    }

    /// What the air adds in each hour of a flight.
    fn airs(&self, aircraft: &Aircraft, segments: &[Segment]) -> Vec<AirOf<'a>> {
        let hours: BTreeSet<Hour> = segments.iter().map(Segment::hour).collect();
        let air = |hour: Hour| {
            // An hour without weather is left out.
            let of = self.hours.get(&hour)?;
            let by_phase = [Phase::Departure, Phase::Approach]
                .map(|phase| added(aircraft.spectrum(phase), &of.absorption));
            Some(AirOf { hour, of, by_phase })
        };
        hours.into_iter().filter_map(air).collect()
    }

    /// The passes of a flight at a point of a cell, on its ground.
    pub fn passes_at(
        &self,
        aircraft: &Aircraft,
        segments: &[Segment],
        at: Point,
        cell: usize,
    ) -> Vec<Pass> {
        let airs = self.airs(aircraft, segments);
        let mut passes: Vec<Pass> = Vec::new();
        let mut lowest = f32::INFINITY;
        for (segment, air, source) in sources_of(aircraft, segments, &airs) {
            let [start, end] = &segment.places;
            let place = [
                at.east - start.at.east,
                at.north - start.at.north,
                self.terrain.ellipsoid[cell] - start.altitude,
            ];
            let along = [end.at.east - start.at.east, end.at.north - start.at.north];
            let length = along[0] * along[0] + along[1] * along[1];
            let share = (place[0] * along[0] + place[1] * along[1]) / length;
            let share = if length > 0.0 {
                share.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let nearest = start.at.moved((along[0], along[1]), share);
            if nearest.distance(at) > REACH_M {
                continue;
            }
            let heard = source.heard(place, gain(&air.of.weather)(self.terrain.sea[cell]));
            let pass = Pass {
                level: heard.level,
                ms: heard.ms,
                distance: heard.distance,
                phase: segment.emissions[0].level.phase,
                energy: heard.energy,
            };
            match passes.last_mut() {
                Some(current) if !is_another(current.level, lowest, heard.level) => {
                    let energy = current.energy + heard.energy;
                    if heard.level > current.level {
                        *current = pass;
                        lowest = heard.level;
                    }
                    current.energy = energy;
                    lowest = lowest.min(heard.level);
                }
                _ => {
                    passes.push(pass);
                    lowest = heard.level;
                }
            }
        }
        passes.retain(|pass| pass.level >= FAINTEST);
        passes
    }

    /// Adds a pass into the maps, if it is loud enough, and makes ready for the next one.
    fn end_pass(&self, walk: &mut Walk, cell: usize) {
        let highest = std::mem::replace(&mut walk.highest[cell], f32::NEG_INFINITY);
        walk.lowest[cell] = f32::NEG_INFINITY;
        let is_heard = highest >= FAINTEST;
        for (map, energies) in walk.maps.iter().zip(&mut walk.energies) {
            let energy = std::mem::take(&mut energies[cell]);
            if is_heard && energy > 0.0 {
                self.energies[map * self.grid.len() + cell]
                    .fetch_add(f64::from(energy).round() as u64, Relaxed);
            }
        }
        if highest >= LEVELS[0] {
            let first = (walk.pass_map[cell] as usize * self.grid.len() + cell) * LEVELS.len();
            for (i, _) in LEVELS
                .iter()
                .enumerate()
                .filter(|(_, level)| highest >= **level)
            {
                self.passes[first + i].fetch_add(1, Relaxed);
            }
        }
    }

    /// The gains of the air of an hour, shared by the threads at this hour and freed by the last to leave it.
    fn gains(&self, all: &mut Vec<(Hour, Arc<Gains>)>, air: &AirOf) -> usize {
        if let Some(known) = all.iter().position(|(hour, _)| *hour == air.hour) {
            return known;
        }
        let mut shared = self.gains.lock().unwrap();
        let known = shared.get(&air.hour).and_then(Weak::upgrade);
        let gains = known.unwrap_or_else(|| {
            // It falls with the elevation.
            let lowest = self.terrain.sea.iter().copied().fold(f64::MAX, f64::min);
            let gains = Arc::new(Gains {
                weather: air.of.weather,
                cells: unset(self.grid.rows),
                most: f64::from(gain(&air.of.weather)(lowest)),
                corners: self
                    .tiers
                    .iter()
                    .map(|tier| unset(tier.blocks.rows + 1))
                    .collect(),
            });
            shared.insert(air.hour, Arc::downgrade(&gains));
            gains
        });
        all.push((air.hour, gains));
        all.len() - 1
    }

    /// What the air adds along a row, with a group more at the end.
    fn gains_of<'b>(&self, gains: &'b Gains, row: usize) -> &'b [f32] {
        gains.cells[row].get_or_init(|| {
            let first = row * self.grid.columns;
            let sea = &self.terrain.sea[first..first + self.grid.columns];
            grouped(sea.iter().copied().map(gain(&gains.weather)))
        })
    }

    /// How far along the ground a segment may make a level heard, in metres, if it can.
    fn reach(&self, emitter: &Emitter, gains: &Gains, level: f64) -> Option<f64> {
        let distance = emitter.source.reach(level, gains.most);
        let reach = self.along_ground(emitter.segment, distance)?;
        Some(reach.min(REACH_M))
    }

    /// How far along the ground a place may be within a distance of a segment, in metres, if it can.
    fn along_ground(&self, segment: &Segment, distance: f64) -> Option<f64> {
        let [a, b] = segment.places.map(|place| place.altitude);
        let above = (a.min(b) - self.terrain.highest).max(0.0);
        (distance >= above).then(|| (distance * distance - above * above).sqrt())
    }

    /// The cells within a distance of a segment along the ground, in metres, by row.
    fn cells(&self, segment: &Segment, reach: f64) -> impl Fn(usize) -> Range<usize> {
        let columns = self.cells.columns(segment, reach);
        move |row| {
            let (columns, map) = (columns(row), self.grid.columns_of(row));
            let first = row * self.grid.columns;
            first + columns.start.max(map.start)..first + columns.end.min(map.end)
        }
    }

    /// Cells of a same row, seen from a segment, and those that make their last group whole, wherever they are.
    fn row<'b>(&'b self, segment: &Segment, cells: Range<usize>, gains: &'b Gains) -> Row<'b> {
        let start = &segment.places[0];
        let cells = cells.start..cells.start + cells.len().next_multiple_of(GROUP);
        let row = cells.start / self.grid.columns;
        let first = row * self.grid.columns;
        let at = self.grid.centre_at(row, 0);
        let gains = self.gains_of(gains, row);
        Row {
            first: cells.start - first,
            east: (at.east - start.at.east) as f32,
            north: (at.north - start.at.north) as f32,
            side: self.grid.side as f32,
            from: start.altitude as f32,
            grounds: &self.grounds[cells.clone()],
            gains: &gains[cells.start - first..cells.end - first],
        }
    }
}

impl Walk {
    /// Adds what is heard of a segment at some cells. Where another pass begins, `end` ends the current one first.
    fn follow(
        &mut self,
        cells: Range<usize>,
        emitter: &Emitter,
        levels: &[f32],
        energies: &[f32],
        mut end: impl FnMut(&mut Self, usize),
    ) {
        let (slot, map) = (emitter.slot, emitter.pass_map);
        let levels = &levels[..cells.len()];
        if self.at(cells.clone(), slot).add(levels, energies, map) {
            return;
        }
        for (cell, level) in cells.clone().zip(levels) {
            if is_another(self.highest[cell], self.lowest[cell], *level) {
                end(self, cell);
            }
        }
        // None begins any more.
        let is_added = self.at(cells, slot).add(levels, energies, map);
        debug_assert!(is_added);
    }

    /// What the flight has at some cells.
    fn at(&mut self, cells: Range<usize>, slot: usize) -> Current<'_> {
        Current {
            heard: &self.heard[cells.clone()],
            highest: &mut self.highest[cells.clone()],
            lowest: &mut self.lowest[cells.clone()],
            pass_map: &mut self.pass_map[cells.clone()],
            energies: &mut self.energies[slot][cells],
        }
    }

    fn new(cells: usize, is_heard: bool) -> Self {
        Self {
            heard: vec![is_heard; cells],
            highest: vec![f32::NEG_INFINITY; cells],
            lowest: vec![f32::NEG_INFINITY; cells],
            pass_map: vec![0; cells],
            maps: Vec::new(),
            energies: Vec::new(),
            gains: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anp;
    use crate::movements;
    use crate::path;
    use crate::place::LatLon;
    use crate::source::tests::{STILL, departure, sound};
    use crate::tracks::State;

    fn grid() -> Grid {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        Grid::new(at, 12, 500)
    }

    /// The segments of a departure from the west of the map; `late` moves it on in time.
    pub fn segments(grid: &Grid, terrain: &Terrain, late: i64) -> Vec<Segment> {
        let from = grid.centre.moved((-1.0, 0.0), 6_000.0);
        let mut states: Vec<State> = departure(from, 0);
        let sound = sound(&states, &[]);
        for state in &mut states {
            state.cell = grid.cell_at(state.at);
            state.ms += late;
        }
        let (up, down) = movements::of(&states);
        path::segments(&states, &sound, up, down, terrain)
    }

    pub fn hours(maps: [usize; 2]) -> BTreeMap<Hour, HourOf> {
        let hour = |i: usize| (Hour(i as i64), HourOf::new(STILL, maps[i], maps[i]));
        BTreeMap::from([hour(0), hour(1)])
    }

    #[test]
    fn the_segments_follow_each_other_from_the_ground() {
        let grid = grid();
        let segments = segments(&grid, &Terrain::flat(&grid), 0);
        assert_eq!(segments[0].run, Some(path::Run::TakeOff));
        for pair in segments.windows(2) {
            assert_eq!(pair[0].places[1], pair[1].places[0]);
        }
        // None changes the speed by more than 10.29 m/s.
        assert!(
            segments
                .iter()
                .all(|s| (s.emissions[1].speed - s.emissions[0].speed).abs() < 10.3)
        );
    }

    #[test]
    fn a_cell_adds_every_segment_and_counts_a_pass() {
        let grid = grid();
        let terrain = Terrain::flat(&grid);
        let segments = segments(&grid, &terrain, 0);
        let a320 = &anp::aircraft()["A320-211"];
        let hours = hours([0, 0]);
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, false);
        exposure.add_all(1, &Progress::begin(""), |_| Some((a320, segments.clone())));
        let air = [Phase::Departure, Phase::Approach]
            .map(|phase| added(a320.spectrum(phase), &hours[&Hour(0)].absorption));
        let gain = STILL.at_elevation(0.0).impedance_gain() as f32;
        let mut counted = 0;
        for cell in (0..grid.len()).filter(|cell| grid.holds(*cell)) {
            let at = grid.centre_of(cell);
            let (mut energy, mut highest) = (0.0, f32::MIN);
            for segment in &segments {
                let first = segment.places[0];
                let place = [
                    at.east - first.at.east,
                    at.north - first.at.north,
                    -first.altitude,
                ];
                let curves = segment.emissions.map(|end| &air[end.level.phase as usize]);
                let heard = Source::new(segment, a320, curves).heard(place, gain);
                energy += heard.energy;
                highest = heard.level.max(highest);
            }
            // A pass too faint is left out.
            let expected = if highest >= FAINTEST { energy } else { 0.0 };
            assert!((exposure.energy(0, cell) - expected).abs() <= 1.0 + expected * 1e-5);
            for (i, level) in LEVELS.iter().enumerate() {
                let pass = u32::from(highest >= *level);
                assert_eq!(exposure.passes(0, cell, i), pass);
                counted += pass;
            }
        }
        assert!(counted > 100, "{counted}");
    }

    #[test]
    fn a_point_at_the_centre_of_a_cell_hears_what_the_cell_does() {
        let grid = grid();
        let terrain = Terrain::flat(&grid);
        let segments = segments(&grid, &terrain, 0);
        let a320 = &anp::aircraft()["A320-211"];
        let hours = hours([0, 0]);
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, false);
        exposure.add_all(1, &Progress::begin(""), |_| Some((a320, segments.clone())));
        for cell in (0..grid.len()).step_by(7).filter(|cell| grid.holds(*cell)) {
            let passes = exposure.passes_at(a320, &segments, grid.centre_of(cell), cell);
            let energy: f64 = passes.iter().map(|pass| pass.energy).sum();
            assert!(
                (exposure.energy(0, cell) / energy.max(1.0) - 1.0).abs() < 1e-3 || energy == 0.0
            );
            let loud = passes.iter().filter(|pass| pass.level >= LEVELS[1]).count();
            assert_eq!(exposure.passes(0, cell, 1) as usize, loud);
        }
    }

    #[test]
    fn the_hours_go_into_their_maps_whatever_the_threads() {
        let grid = grid();
        let terrain = Terrain::flat(&grid);
        // One flight every 6 minutes for two hours: 10 in each, whose maps are the sets 1 and 0.
        let flights: Vec<_> = (0..20)
            .map(|i| segments(&grid, &terrain, i * 360_000))
            .collect();
        let a320 = &anp::aircraft()["A320-211"];
        let mut hours = hours([1, 0]);
        // Another air, for one taken from the wrong hour to be seen.
        let thin = Weather {
            pressure: 900.0,
            ..STILL
        };
        hours.insert(Hour(1), HourOf::new(thin, 0, 0));
        let run = |threads: usize, flights: &[Vec<Segment>]| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
            pool.build().unwrap().install(|| {
                let exposure = Exposure::new(&grid, &terrain, &hours, 2, false);
                exposure.add_all(flights.len(), &Progress::begin(""), |i| {
                    Some((a320, flights[i].clone()))
                });
                let values: Vec<(f64, f64, u32, u32)> = (0..grid.len())
                    .map(|cell| {
                        (
                            exposure.energy(0, cell),
                            exposure.energy(1, cell),
                            exposure.passes(0, cell, 0),
                            exposure.passes(1, cell, 0),
                        )
                    })
                    .collect();
                values
            })
        };
        let both = run(1, &flights);
        assert_eq!(both, run(4, &flights));
        // Each hour alone gives its own map.
        let (early, late) = (run(1, &flights[..10]), run(1, &flights[10..]));
        for (cell, both) in both.iter().enumerate() {
            let (late, early) = (late[cell], early[cell]);
            assert_eq!(*both, (late.0, early.1, late.2, early.3));
        }
        let below: Point = grid.centre;
        let (late, early, passes, others) = both[grid.cell_at(below).unwrap()];
        assert_eq!((passes, others), (10, 10));
        assert!(late > 0.0 && late < early);
    }

    /// Numbers from 0 to 1, always the same.
    fn numbers() -> impl FnMut() -> f64 {
        let mut seed = 1_u64;
        move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f64 / (1_u64 << 24) as f64
        }
    }

    /// How far a point is from a segment, along the ground.
    fn from_segment(at: Point, [a, b]: [Point; 2]) -> f64 {
        let (dx, dy) = (b.east - a.east, b.north - a.north);
        let squared = dx * dx + dy * dy;
        let along = (at.east - a.east) * dx + (at.north - a.north) * dy;
        let share = if squared > 0.0 {
            (along / squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        at.distance(a.moved((dx, dy), share))
    }

    #[test]
    fn the_squares_near_a_segment_are_all_found_and_no_other() {
        let lattice = Lattice {
            origin: Point {
                east: -5_000.0,
                north: 3_000.0,
            },
            side: 250.0,
            columns: 40,
            rows: 30,
        };
        let map = grid();
        let mut segment = segments(&map, &Terrain::flat(&map), 0)[10];
        let mut number = numbers();
        let mut found = 0;
        for i in 0..2_000 {
            // On the squares and around them.
            for place in &mut segment.places {
                place.at = Point {
                    east: -10_000.0 + 20_000.0 * number(),
                    north: 20_000.0 * number(),
                };
            }
            let [a, b] = segment.places.map(|place| place.at);
            match i % 5 {
                0 => segment.places[1].at.north = a.north,
                1 => segment.places[1].at.east = a.east,
                2 => segment.places[1].at = a,
                3 => segment.places[1].at = a.moved((b.east - a.east, b.north - a.north), 0.01),
                _ => {}
            }
            let ends = segment.places.map(|place| place.at);
            let reach = 6_000.0 * number();
            let is_near = |row: usize, column: usize| {
                let middle = |origin: f64, index: usize| origin + (index as f64 + 0.5) * 250.0;
                let at = Point {
                    east: middle(-5_000.0, column),
                    north: middle(3_000.0, row),
                };
                from_segment(at, ends) <= reach
            };
            let (rows, columns) = (
                lattice.rows(&segment, reach),
                lattice.columns(&segment, reach),
            );
            for row in 0..lattice.rows {
                let near: Vec<usize> = (0..lattice.columns)
                    .filter(|column| is_near(row, *column))
                    .collect();
                assert!(near.is_empty() || rows.contains(&row), "{row} {ends:?}");
                assert!(columns(row).eq(near.iter().copied()), "{row} {ends:?}");
                found += near.len();
            }
            // None too many, but where the squares are narrower than the segment is round.
            let highest = ends[0].north.max(ends[1].north) + reach;
            let lowest = ends[0].north.min(ends[1].north) - reach;
            for row in rows {
                let north = 3_000.0 + (row as f64 + 0.5) * 250.0;
                assert!((lowest..=highest).contains(&north));
            }
        }
        assert!(found > 100_000, "{found}");
    }

    #[test]
    fn a_square_just_at_the_reach_is_near() {
        // Of a side whose quotients are exact.
        let lattice = Lattice {
            origin: Point {
                east: 0.0,
                north: 0.0,
            },
            side: 256.0,
            columns: 8,
            rows: 8,
        };
        let map = grid();
        let mut segment = segments(&map, &Terrain::flat(&map), 0)[10];
        // A point at the centre of a column, some of them out of the lattice.
        for (column, expected) in [(-2.0, 0..0), (-1.0, 0..1), (1.0, 0..3), (7.0, 6..8)] {
            for place in &mut segment.places {
                place.at = Point {
                    east: (column + 0.5) * 256.0,
                    north: 2.5 * 256.0,
                };
            }
            assert_eq!(lattice.columns(&segment, 256.0)(2), expected, "{column}");
            assert_eq!(lattice.rows(&segment, 256.0), 1..4);
        }
    }

    #[test]
    fn another_pass_begins_after_a_fall_and_a_rise() {
        for (highest, lowest, level, expected) in [
            (60.0, 49.0, 60.0, true),
            (59.0, 49.0, 60.0, false),
            (60.0, 49.0, 59.0, false),
            (60.0, 55.0, 80.0, false),
        ] {
            assert_eq!(is_another(highest, lowest, level), expected);
        }
    }

    /// Hills of up to 600 m, whose elevation over the sea is another.
    fn hills(grid: &Grid) -> Terrain {
        let ground = |cell| {
            let at = grid.centre_of(cell);
            300.0 * (1.0 + libm::sin(at.east / 1_500.0) * libm::cos(at.north / 2_300.0))
        };
        let ellipsoid: Vec<f64> = (0..grid.len()).map(ground).collect();
        Terrain {
            sea: ellipsoid.iter().map(|ground| 3.0 * ground).collect(),
            highest: ellipsoid.iter().copied().fold(f64::MIN, f64::max),
            ellipsoid,
        }
    }

    #[test]
    fn a_flight_that_comes_back_is_heard_twice() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(at, 30, 1_000);
        let terrain = hills(&grid);
        // Once in the south of the map, then higher in the north ten minutes later.
        let moved = |north: f64, higher: f64, late: i64| {
            let mut segments = segments(&grid, &terrain, late);
            for segment in &mut segments {
                segment.run = None;
                for place in &mut segment.places {
                    place.at = place.at.moved((0.0, 1.0), north);
                    place.altitude += 700.0 + higher;
                }
            }
            segments
        };
        let both = [moved(-6_000.0, 0.0, 0), moved(4_000.0, 300.0, 600_000)].concat();
        let a320 = &anp::aircraft()["A320-211"];
        let hours = hours([0, 0]);
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, false);
        exposure.add_all(1, &Progress::begin(""), |_| Some((a320, both.clone())));
        let (mut twice, mut once_of_two, mut cells, mut others) = (0, 0, 0, 0);
        for cell in (0..grid.len()).filter(|cell| grid.holds(*cell)) {
            let passes = exposure.passes_at(a320, &both, grid.centre_of(cell), cell);
            let energy: f64 = passes.iter().map(|pass| pass.energy).sum();
            assert!(
                (exposure.energy(0, cell) - energy).abs() <= 2.0 + energy * 2e-3,
                "{cell}"
            );
            for (i, level) in LEVELS.iter().enumerate() {
                let loud = passes.iter().filter(|pass| pass.level >= *level).count();
                others += usize::from(exposure.passes(0, cell, i) as usize != loud);
            }
            cells += 1;
            twice += usize::from(passes.len() == 2);
            once_of_two += usize::from(passes.len() == 1);
        }
        // A level at the very edge may fall on either side: the map computes with fewer digits.
        assert!(others * 1_000 <= cells, "{others} of {cells}");
        assert!(twice > 100 && once_of_two > 100, "{twice} {once_of_two}");
    }

    #[test]
    fn a_point_hears_what_is_within_reach_of_a_segment() {
        let grid = grid();
        let terrain = Terrain::flat(&grid);
        // So loud that only the distance along the ground decides.
        let mut segment = segments(&grid, &terrain, 0)[20];
        for emission in &mut segment.emissions {
            emission.level.lamax = emission.level.lamax.map(|level| level + 80.0);
            emission.level.sel = emission.level.sel.map(|level| level + 80.0);
        }
        let start = grid.centre.moved((1.0, 0.0), -3_000.0);
        // 100 km to the north-east.
        let along = (0.6, 0.8);
        segment.places[0].at = start;
        segment.places[1].at = start.moved(along, 100_000.0);
        let a320 = &anp::aircraft()["A320-211"];
        let hours = hours([0, 0]);
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, false);
        for (far, aside, is_heard) in [
            (-25_000.0, 0.0, true),
            (-35_000.0, 0.0, false),
            (0.0, 25_000.0, true),
            (50_000.0, 25_000.0, true),
            (50_000.0, -25_000.0, true),
            (50_000.0, 35_000.0, false),
            (100_000.0, -25_000.0, true),
            (125_000.0, 0.0, true),
            (135_000.0, 0.0, false),
        ] {
            let at = start.moved(along, far).moved((-0.8, 0.6), aside);
            let passes = exposure.passes_at(a320, &[segment], at, 0);
            assert_eq!(passes.len(), usize::from(is_heard), "{far} {aside}");
        }
    }
}
