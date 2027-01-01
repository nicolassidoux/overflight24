//! The fast computation, if asked for (`docs/METHOD.md`, section 12): far from a segment, its sound is computed at the
//! corners of blocks of cells, and summed there; it is spread over the cells once, at the end of each pass.

use std::ops::Range;

use super::{Emitter, Exposure, FAINTEST, GROUP, Gains, Lattice, Walk, gain, grouped};
use crate::anp::Aircraft;
use crate::grid::{Grid, Point};
use crate::math::log10;
use crate::noise::{Row, energy, max};
use crate::path::Segment;
use crate::terrain::Terrain;

// Chosen by us, after the errors and the times measured with several values of each (`docs/METHOD.md`, section 12).

/// The widest blocks, in metres. Those of each next tier are half as wide, down to two cells.
const WIDEST_M: f64 = 2_000.0;
/// A fourth, finer tier was tried with cells of 100 m: no faster, and wrong by more close to the aircraft.
const TIERS: usize = 3;
/// A block serves for the segments further than this many times its side. With 2.5 to 3, the errors nearly double.
const AWAY: f64 = 4.0;
/// Around a corner, the sound is computed at the lowest ground and at the highest, at least this far apart, in metres.
const APART_M: f64 = 20.0;
/// Where they are no further apart than this, once does, in the middle.
const FLAT_M: f32 = 200.0;
/// A fainter segment, in dB(A), weighs nothing in a pass of 30 dB(A).
const WEIGHS: f64 = 10.0;

/// A value at the corners of a block, from the south-west to the north-east, each at the lowest ground, then at the highest.
type Corners<T> = [T; 8];

/// The blocks of a size. A corner is at the centre of a cell: the first one of the block it is the south-west of.
pub struct Tier {
    /// The side of a block, in cells.
    step: usize,
    pub(super) blocks: Lattice,
    /// The columns of the blocks that hold a cell of the map, by row.
    held: Vec<Range<usize>>,
    /// The lowest and the highest ground around each corner, then the middle of the two, in metres over the ellipsoid.
    grounds: [Vec<f32>; 3],
    /// What is added to them for the elevation over the sea.
    to_sea: Vec<f64>,
}

/// The tiers of a map, the widest first.
pub fn tiers(grid: &Grid, terrain: &Terrain) -> Vec<Tier> {
    let steps = (1..).map(|i| 1 << i);
    let mut tiers: Vec<Tier> = steps
        .take_while(|step| *step as f64 * grid.side <= WIDEST_M)
        .map(|step| Tier::new(grid, terrain, step))
        .collect();
    tiers.reverse();
    tiers.truncate(TIERS);
    tiers
}

impl Tier {
    fn new(grid: &Grid, terrain: &Terrain, step: usize) -> Self {
        let (columns, rows) = (grid.columns.div_ceil(step), grid.rows.div_ceil(step));
        let held = |row: usize| {
            let cells = (row * step..((row + 1) * step).min(grid.rows)).map(|r| grid.columns_of(r));
            cells
                .filter(|cells| !cells.is_empty())
                .map(|cells| cells.start / step..cells.end.div_ceil(step))
                .reduce(union)
                .unwrap_or(0..0)
        };
        let (mut grounds, mut to_sea) = ([const { Vec::new() }; 3], Vec::new());
        // The cells between a corner and the next ones, on both sides: its value has no weight in the others.
        let around = |node: usize| (node * step).saturating_sub(step - 1)..(node + 1) * step;
        for row in 0..=rows {
            for column in 0..=columns {
                let (mut lowest, mut highest, mut sea) = (f64::MAX, f64::MIN, 0.0);
                for r in around(row).take_while(|r| *r < grid.rows) {
                    let (cells, map) = (around(column), grid.columns_of(r));
                    for c in cells.start.max(map.start)..cells.end.min(map.end) {
                        let cell = r * grid.columns + c;
                        let ground = terrain.ellipsoid[cell];
                        (lowest, highest) = (lowest.min(ground), highest.max(ground));
                        sea = terrain.sea[cell] - ground;
                    }
                }
                if lowest > highest {
                    // No cell of the map is near.
                    (lowest, highest) = (0.0, 0.0);
                }
                let middle = (lowest + highest) / 2.0;
                let lowest = lowest.min(middle - APART_M / 2.0);
                let highest = highest.max(middle + APART_M / 2.0);
                for (of, ground) in grounds.iter_mut().zip([lowest, highest, middle]) {
                    of.push(ground as f32);
                }
                to_sea.push(sea);
            }
        }
        Self {
            step,
            blocks: Lattice {
                origin: grid.origin,
                side: grid.side * step as f64,
                columns,
                rows,
            },
            held: (0..rows).map(held).collect(),
            grounds: grounds.map(|grounds| grouped(grounds.into_iter())),
            to_sea,
        }
    }

    /// The corners in a row.
    fn nodes(&self) -> usize {
        self.blocks.columns + 1
    }

    /// What the air adds to a level along a row of corners, in dB, at each of the grounds; `i` is the place of the tier.
    fn gains<'a>(&self, i: usize, row: usize, gains: &'a Gains) -> &'a [Vec<f32>; 3] {
        gains.corners[i][row].get_or_init(|| {
            let nodes = row * self.nodes()..(row + 1) * self.nodes();
            self.grounds.each_ref().map(|grounds| {
                let sea = std::iter::zip(&grounds[nodes.clone()], &self.to_sea[nodes.clone()]);
                let sea = sea.map(|(ground, to_sea)| f64::from(*ground) + to_sea);
                grouped(sea.map(gain(&gains.weather)))
            })
        })
    }

    /// The blocks that a place within a distance of a segment along the ground, in metres, may be in, by row.
    fn near(&self, segment: &Segment, reach: f64) -> impl Fn(usize) -> Range<usize> {
        self.blocks.columns(segment, self.to_centre(reach))
    }

    /// The same for the rows.
    fn rows_near(&self, segment: &Segment, reach: f64) -> Range<usize> {
        self.blocks.rows(segment, self.to_centre(reach))
    }

    /// Its centre is no further than half a diagonal more.
    fn to_centre(&self, reach: f64) -> f64 {
        reach + self.blocks.side * std::f64::consts::FRAC_1_SQRT_2
    }

    fn corner(&self, row: usize, column: usize) -> Point {
        let at = |origin: f64, index: usize| {
            let cell = self.blocks.side / self.step as f64;
            origin + index as f64 * self.blocks.side + cell / 2.0
        };
        Point {
            east: at(self.blocks.origin.east, column),
            north: at(self.blocks.origin.north, row),
        }
    }
}

/// The least range that holds two.
fn union(a: Range<usize>, b: Range<usize>) -> Range<usize> {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    a.start.min(b.start)..a.end.max(b.end)
}

fn common(a: Range<usize>, b: Range<usize>) -> Range<usize> {
    a.start.max(b.start)..a.end.min(b.end)
}

/// Blocks side by side in a row, or cells.
struct Span {
    row: usize,
    columns: Range<usize>,
}

/// What a thread needs besides its walk, which holds the sound of the segments near the cells.
pub struct Sums {
    tiers: Vec<SumsOf>,
    /// The sound from afar at the cells of a block, by rows: the highest level, and the energies by map.
    levels: Vec<f32>,
    energies: Vec<Vec<f32>>,
    /// Whether a pass has begun at a cell, near a segment, since the last end of one at its block.
    begun: Vec<bool>,
}

/// The sums of a tier, by block, over the current pass.
struct SumsOf {
    levels: Corners<Vec<f32>>,
    /// By map, as in the walk.
    energies: Vec<Corners<Vec<f32>>>,
    /// What is heard of the current segment along two rows of corners, the even one first: the row, then the levels and
    /// the energies at the two grounds.
    lines: [Line; 2],
}

struct Line {
    row: Option<usize>,
    heard: [[Vec<f32>; 2]; 2],
}

impl Sums {
    pub fn new(exposure: &Exposure) -> Self {
        let of = |tier: &Tier| {
            let count = tier.blocks.columns * tier.blocks.rows;
            let line = || vec![0.0; tier.nodes() + GROUP];
            SumsOf {
                levels: std::array::from_fn(|_| vec![f32::NEG_INFINITY; count]),
                energies: Vec::new(),
                lines: std::array::from_fn(|_| Line {
                    row: None,
                    heard: std::array::from_fn(|_| [line(), line()]),
                }),
            }
        };
        let widest = &exposure.tiers[0];
        Self {
            tiers: exposure.tiers.iter().map(of).collect(),
            levels: vec![0.0; widest.step * widest.step],
            energies: Vec::new(),
            begun: vec![false; exposure.grid.len()],
        }
    }

    /// Makes room for the energies of so many maps.
    fn reserve(&mut self, blocks: &mut Walk, maps: usize) {
        while self.energies.len() < maps {
            self.energies.push(vec![0.0; self.levels.len()]);
            blocks.energies.push(vec![0.0; blocks.heard.len()]);
            for tier in &mut self.tiers {
                let count = tier.levels[0].len();
                tier.energies
                    .push(std::array::from_fn(|_| vec![0.0; count]));
            }
        }
    }
}

impl SumsOf {
    /// Computes the sound of a segment along a row of corners.
    fn hear(
        &mut self,
        tier: &Tier,
        row: usize,
        columns: Range<usize>,
        emitter: &Emitter,
        gains: &[Vec<f32>; 3],
    ) {
        let (count, start) = (columns.len(), &emitter.segment.places[0]);
        let whole = columns.start..columns.start + count.next_multiple_of(GROUP);
        let first = row * tier.nodes();
        let nodes = first + whole.start..first + whole.end;
        let at = tier.corner(row, columns.start);
        let line = &mut self.lines[row % 2];
        line.row = Some(row);
        let [low, high] = &mut line.heard;
        let hear = |grounds: &[f32], gains: &[f32], [levels, energies]: &mut [Vec<f32>; 2]| {
            let row = Row {
                first: 0,
                east: (at.east - start.at.east) as f32,
                north: (at.north - start.at.north) as f32,
                side: tier.blocks.side as f32,
                from: start.altitude as f32,
                grounds: &grounds[nodes.clone()],
                gains: &gains[whole.clone()],
            };
            let (levels, energies) = (&mut levels[whole.clone()], &mut energies[whole.clone()]);
            emitter.source.hear::<true>(&row, levels, energies);
        };
        let heard = first + columns.start..first + columns.end;
        let is_flat = std::iter::zip(&tier.grounds[0][heard.clone()], &tier.grounds[1][heard])
            .all(|(low, high)| high - low <= FLAT_M);
        if is_flat {
            hear(&tier.grounds[2], &gains[2], low);
            for (low, high) in low.iter().zip(high) {
                high[columns.clone()].copy_from_slice(&low[columns.clone()]);
            }
        } else {
            hear(&tier.grounds[0], &gains[0], low);
            hear(&tier.grounds[1], &gains[1], high);
        }
    }

    /// Adds the sound of a segment, heard at their corners, to blocks side by side.
    fn add(&mut self, tier: &Tier, row: usize, columns: Range<usize>, slot: usize) {
        if columns.is_empty() {
            return;
        }
        let first = row * tier.blocks.columns;
        let blocks = first + columns.start..first + columns.end;
        for corner in 0..8 {
            let (north, east, ground) = (corner / 4, corner / 2 % 2, corner % 2);
            let [levels, energies] = &self.lines[(row + north) % 2].heard[ground];
            let nodes = columns.start + east..columns.end + east;
            add(
                &mut self.levels[corner][blocks.clone()],
                &mut self.energies[slot][corner][blocks.clone()],
                &levels[nodes.clone()],
                &energies[nodes],
            );
        }
    }
}

/// Adds levels and energies to the highest levels and to the sums.
fn add(highest: &mut [f32], sums: &mut [f32], levels: &[f32], energies: &[f32]) {
    #[inline(always)]
    fn all(highest: &mut [f32], sums: &mut [f32], levels: &[f32], energies: &[f32]) {
        let count = highest.len();
        let (sums, levels, energies) = (&mut sums[..count], &levels[..count], &energies[..count]);
        for i in 0..count {
            highest[i] = max(levels[i], highest[i]);
            sums[i] += energies[i];
        }
    }
    /// The same operations, eight blocks at once: the same bits.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn by_eight(highest: &mut [f32], sums: &mut [f32], levels: &[f32], energies: &[f32]) {
        all(highest, sums, levels, energies);
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has these instructions.
        return unsafe { by_eight(highest, sums, levels, energies) };
    }
    all(highest, sums, levels, energies);
}

/// A block whose sound is spread over its cells.
struct Spread<'a> {
    /// Its side, in cells, and the ground at its corners.
    step: usize,
    grounds: Corners<f32>,
    /// The ground of the cells of the map, from the first of the block on, and how many are in a row.
    cells: &'a [f32],
    columns: usize,
    /// Its place among the cells of a block of the widest tier, `width` in a row.
    first: usize,
    width: usize,
}

impl Spread<'_> {
    /// Keeps the highest of the levels in `to`; or with `ENERGY`, adds the energies.
    fn add<const ENERGY: bool>(&self, values: Corners<f32>, to: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has these instructions.
            return unsafe { self.add_by_eight::<ENERGY>(values, to) };
        }
        self.add_all::<ENERGY>(values, to);
    }

    /// The same operations, eight cells at once: the same bits.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn add_by_eight<const ENERGY: bool>(&self, values: Corners<f32>, to: &mut [f32]) {
        self.add_all::<ENERGY>(values, to);
    }

    /// Between the corners, the decibels are taken as linear with the ground, then with the place.
    #[inline(always)]
    fn add_all<const ENERGY: bool>(&self, values: Corners<f32>, to: &mut [f32]) {
        let values = if ENERGY {
            // A sum may be zero.
            values.map(|energy| 10.0 * log10(max(energy, 1e-30)))
        } else {
            values
        };
        // At each corner, the value at a ground of zero, and what a metre more adds.
        let lines: [[f32; 2]; 4] = std::array::from_fn(|i| {
            let (low, high) = (2 * i, 2 * i + 1);
            let slope = (values[high] - values[low]) / (self.grounds[high] - self.grounds[low]);
            [values[low] - slope * self.grounds[low], slope]
        });
        let share = |i: usize| i as f32 / self.step as f32;
        let between = |a: f32, b: f32, share: f32| a + (b - a) * share;
        for (r, cells) in self.cells.chunks(self.columns).take(self.step).enumerate() {
            // Written out: the compiler would call a function for arrays of arrays.
            let along = |i: usize, k: usize| between(lines[i][k], lines[i + 2][k], share(r));
            let (west, east) = ([along(0, 0), along(0, 1)], [along(1, 0), along(1, 1)]);
            let count = self.step.min(cells.len());
            let to = &mut to[self.first + r * self.width..][..count];
            for (c, (to, ground)) in to.iter_mut().zip(&cells[..count]).enumerate() {
                let at_zero = between(west[0], east[0], share(c));
                let slope = between(west[1], east[1], share(c));
                let value = at_zero + slope * ground;
                *to = if ENERGY {
                    *to + energy(value)
                } else {
                    max(value, *to)
                };
            }
        }
    }
}

impl Exposure<'_> {
    /// Adds a flight. `blocks` holds the current passes at the blocks of the widest tier, by their mean level.
    pub(super) fn add_fast(
        &self,
        walk: &mut Walk,
        blocks: &mut Walk,
        sums: &mut Sums,
        aircraft: &Aircraft,
        segments: &[Segment],
    ) {
        let emitters = self.start(walk, aircraft, segments);
        sums.reserve(blocks, walk.maps.len());
        let heard = self.blocks_heard(walk, &emitters);
        let mut levels = vec![0.0; self.grid.columns + GROUP];
        let mut energies = vec![0.0; self.grid.columns + GROUP];
        for emitter in &emitters {
            let gains = walk.gains[emitter.gains].1.clone();
            let Some(reach) = self.reach(emitter, &gains, WEIGHS) else {
                continue;
            };
            let widest = &self.tiers[0];
            let mut spans = Vec::new();
            // Those whose centre is within reach: some cells hear a little further than 30 km, others a little less.
            let near = widest.blocks.columns(emitter.segment, reach);
            for row in widest.blocks.rows(emitter.segment, reach) {
                let within = near(row);
                let columns = common(within, heard[row].clone());
                spans.push(Span { row, columns });
            }
            spans.retain(|span| !span.columns.is_empty());
            for i in 0..self.tiers.len() {
                spans = self.add_blocks(walk, blocks, sums, i, &spans, emitter);
            }
            for Span { row, columns } in spans {
                let columns = common(columns, self.grid.columns_of(row));
                if columns.is_empty() {
                    continue;
                }
                let first = row * self.grid.columns;
                let cells = first + columns.start..first + columns.end;
                let row = self.row(emitter.segment, cells.clone(), &gains);
                let levels = &mut levels[..cells.len().next_multiple_of(GROUP)];
                emitter.source.hear::<true>(&row, levels, &mut energies);
                walk.follow(cells, emitter, levels, &energies, |walk, cell| {
                    self.end_pass(walk, cell);
                    sums.begun[cell] = true;
                });
            }
        }
        for (row, columns) in heard.into_iter().enumerate() {
            let first = row * self.tiers[0].blocks.columns;
            for block in columns.map(|column| first + column) {
                if blocks.highest[block] > f32::NEG_INFINITY {
                    self.end_pass_of_block(walk, blocks, sums, block, true);
                }
            }
        }
    }

    /// By row of the widest tier, from the first block where a pass may be heard to the last.
    fn blocks_heard(&self, walk: &Walk, emitters: &[Emitter]) -> Vec<Range<usize>> {
        let widest = &self.tiers[0];
        let mut heard = vec![0..0; widest.blocks.rows];
        for emitter in emitters {
            let gains = &walk.gains[emitter.gains].1;
            let Some(reach) = self.reach(emitter, gains, f64::from(FAINTEST)) else {
                continue;
            };
            let near = widest.near(emitter.segment, reach);
            for row in widest.rows_near(emitter.segment, reach) {
                let near = common(near(row), widest.held[row].clone());
                heard[row] = union(heard[row].clone(), near);
            }
        }
        heard
    }

    /// Adds a segment to the blocks of a tier far enough from it, and gives the others, cut into those of the next tier, or
    /// into cells after the last.
    fn add_blocks(
        &self,
        walk: &mut Walk,
        blocks: &mut Walk,
        sums: &mut Sums,
        i: usize,
        spans: &[Span],
        emitter: &Emitter,
    ) -> Vec<Span> {
        let gains = walk.gains[emitter.gains].1.clone();
        let tier = &self.tiers[i];
        let next = self.tiers.get(i + 1);
        let (step, next) = next.map_or((1, &self.cells), |next| (next.step, &next.blocks));
        let share = tier.step / step;
        let nearer = self.along_ground(emitter.segment, AWAY * tier.blocks.side);
        let near = nearer.map(|reach| tier.near(emitter.segment, reach));
        let mut cut = Vec::new();
        for line in &mut sums.tiers[i].lines {
            line.row = None;
        }
        for (k, Span { row, columns }) in spans.iter().enumerate() {
            for corners in [*row, row + 1] {
                if sums.tiers[i].lines[corners % 2].row != Some(corners) {
                    // Those of the blocks on both sides.
                    let around = &spans[k.saturating_sub(1)..(k + 2).min(spans.len())];
                    let of = around
                        .iter()
                        .filter(|s| s.row == corners || s.row + 1 == corners);
                    let of = of.map(|s| s.columns.clone()).fold(columns.clone(), union);
                    let columns = of.start..of.end + 1;
                    sums.tiers[i].hear(
                        tier,
                        corners,
                        columns,
                        emitter,
                        tier.gains(i, corners, &gains),
                    );
                }
            }
            if i == 0 {
                self.follow_blocks(walk, blocks, sums, *row, columns.clone(), emitter);
            }
            let near = near.as_ref().map_or(0..0, |near| near(*row));
            let mut near = common(near, columns.clone());
            if near.is_empty() {
                near = columns.end..columns.end;
            }
            let of_tier = &mut sums.tiers[i];
            of_tier.add(tier, *row, columns.start..near.start, emitter.slot);
            of_tier.add(tier, *row, near.end..columns.end, emitter.slot);
            if !near.is_empty() {
                let columns = near.start * share..(near.end * share).min(next.columns);
                for row in row * share..((row + 1) * share).min(next.rows) {
                    let columns = columns.clone();
                    cut.push(Span { row, columns });
                }
            }
        }
        cut
    }

    /// Follows the passes at blocks of the widest tier, by the mean of what their corners hear at the lowest ground,
    /// or at the middle one if it is flat.
    fn follow_blocks(
        &self,
        walk: &mut Walk,
        blocks: &mut Walk,
        sums: &mut Sums,
        row: usize,
        columns: Range<usize>,
        emitter: &Emitter,
    ) {
        let [a, b] = [0, 1].map(|i| &sums.tiers[0].lines[i].heard[0][0][columns.start..]);
        let mean = |i: usize| (a[i] + a[i + 1] + b[i] + b[i + 1]) / 4.0;
        let means: Vec<f32> = (0..columns.len()).map(mean).collect();
        let first = row * self.tiers[0].blocks.columns;
        let at = first + columns.start..first + columns.end;
        // Only the levels serve here: the energies are summed by corner.
        let silent = vec![0.0; columns.len()];
        blocks.follow(at, emitter, &means, &silent, |blocks, block| {
            self.end_pass_of_block(walk, blocks, sums, block, false);
        });
    }

    /// Ends the pass at a block of the widest tier: spreads the sound from afar over its cells, adds to it that of the
    /// segments near them, and empties the block.
    fn end_pass_of_block(
        &self,
        walk: &mut Walk,
        blocks: &mut Walk,
        sums: &mut Sums,
        block: usize,
        is_last: bool,
    ) {
        blocks.highest[block] = f32::NEG_INFINITY;
        blocks.lowest[block] = f32::NEG_INFINITY;
        let widest = &self.tiers[0];
        let (row, column) = (block / widest.blocks.columns, block % widest.blocks.columns);
        let width = widest.step;
        let rows = row * width..((row + 1) * width).min(self.grid.rows);
        let cells = |row: usize| {
            let columns = column * width..(column + 1) * width;
            let columns = common(columns, self.grid.columns_of(row));
            let first = row * self.grid.columns;
            first + columns.start..first + columns.end.max(columns.start)
        };
        // Its blocks in a tier, with their place among the cells.
        let blocks_of = |tier: &'_ Tier| {
            let (each, step, all) = (width / tier.step, tier.step, tier.blocks.columns);
            let columns = column * each..((column + 1) * each).min(all);
            let rows = row * each..((row + 1) * each).min(tier.blocks.rows);
            rows.flat_map(move |r| columns.clone().map(move |c| (r, c, r * all + c, step)))
        };
        // No cell hears more than the corners around it, or than it did itself.
        let far = self.tiers.iter().zip(&sums.tiers).flat_map(|(tier, sums)| {
            blocks_of(tier).flat_map(|(_, _, at, _)| sums.levels.iter().map(move |of| of[at]))
        });
        let near = rows.clone().flat_map(|row| &walk.highest[cells(row)]);
        let is_heard = far.chain(near.copied()).any(|level| level >= FAINTEST);
        let maps = walk.maps.len();
        sums.levels.fill(f32::NEG_INFINITY);
        for energies in &mut sums.energies[..maps] {
            energies.fill(0.0);
        }
        for (tier, of_tier) in self.tiers.iter().zip(&mut sums.tiers) {
            for (r, c, at, step) in blocks_of(tier) {
                let levels = of_tier.levels.each_mut();
                let levels = levels.map(|of| std::mem::replace(&mut of[at], f32::NEG_INFINITY));
                if levels[0] == f32::NEG_INFINITY {
                    continue;
                }
                let spread = Spread {
                    step,
                    grounds: std::array::from_fn(|i| {
                        tier.grounds[i % 2][(r + i / 4) * tier.nodes() + c + i / 2 % 2]
                    }),
                    cells: &self.grounds[r * step * self.grid.columns + c * step..],
                    columns: self.grid.columns,
                    first: (r * step - rows.start) * width + c * step - column * width,
                    width,
                };
                if is_heard {
                    spread.add::<false>(levels, &mut sums.levels);
                }
                for (of, to) in of_tier.energies[..maps].iter_mut().zip(&mut sums.energies) {
                    let energies = of.each_mut().map(|of| std::mem::take(&mut of[at]));
                    if is_heard && energies[0] > 0.0 {
                        spread.add::<true>(energies, to);
                    }
                }
            }
        }
        for row in rows.clone() {
            for cell in cells(row) {
                let place = (row - rows.start) * width + cell % self.grid.columns - column * width;
                for (of, from) in walk.energies.iter_mut().zip(&sums.energies[..maps]) {
                    of[cell] += from[place];
                }
                // A pass that began here before the block saw it goes on, or it would count twice.
                if std::mem::take(&mut sums.begun[cell]) && !is_last {
                    continue;
                }
                if sums.levels[place] > walk.highest[cell] {
                    walk.highest[cell] = sums.levels[place];
                    walk.pass_map[cell] = blocks.pass_map[block];
                }
                self.end_pass(walk, cell);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::tests::{hours, segments};
    use super::*;
    use crate::anp;
    use crate::place::LatLon;
    use crate::progress::Progress;

    fn grid(side: u32) -> Grid {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        Grid::new(at, 20, side)
    }

    /// A plain in the south, and hills of 600 m in the north.
    fn hills(grid: &Grid) -> Terrain {
        let ground = |cell| {
            let at = grid.centre_of(cell);
            let north = (at.north - grid.centre.north) / 5_000.0;
            300.0 * north.clamp(0.0, 1.0) * (1.0 + libm::sin(at.east / 1_500.0))
        };
        let ellipsoid: Vec<f64> = (0..grid.len()).map(ground).collect();
        Terrain {
            sea: ellipsoid.iter().map(|ground| ground - 45.0).collect(),
            highest: ellipsoid.iter().copied().fold(f64::MIN, f64::max),
            ellipsoid,
        }
    }

    #[test]
    fn the_blocks_are_of_two_kilometres_at_most() {
        for (side, expected) in [
            (500, vec![4, 2]),
            (250, vec![8, 4, 2]),
            (100, vec![16, 8, 4]),
        ] {
            let grid = grid(side);
            let steps = tiers(&grid, &Terrain::flat(&grid)).into_iter();
            assert_eq!(steps.map(|tier| tier.step).collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn the_fast_computation_agrees_with_the_exact_one() {
        let grid = grid(250);
        let terrain = hills(&grid);
        let a320 = &anp::aircraft()["A320-211"];
        // Each flight goes away, then comes back the way it went, in the first hour or over both.
        let flight = |late: i64| {
            let mut there = segments(&grid, &terrain, late);
            // Some turn back early, over cells that still hear them well.
            there.truncate(there.len() - late as usize / 240_000 * 2);
            let turn = there.last().unwrap().places[1].ms;
            let back = there.iter().rev().filter(|segment| segment.run.is_none());
            let back = back.map(|segment| {
                let mut back = *segment;
                back.places.reverse();
                back.emissions.reverse();
                for place in &mut back.places {
                    place.ms = 2 * turn - place.ms;
                }
                back
            });
            there.iter().copied().chain(back).collect::<Vec<_>>()
        };
        let flights: Vec<_> = (0..12).map(|i| flight(i * 240_000)).collect();
        let hours: BTreeMap<_, _> = hours([1, 0]);
        let run = |is_fast: bool, threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
            pool.build().unwrap().install(|| {
                let exposure = Exposure::new(&grid, &terrain, &hours, 2, is_fast);
                exposure.add_all(flights.len(), &Progress::begin(""), |i| {
                    Some((a320, flights[i].clone()))
                });
                let of = |cell| {
                    let energies = [0, 1].map(|map| exposure.energy(map, cell));
                    let passes = [0, 1]
                        .map(|map| [0, 1, 2, 3, 4].map(|level| exposure.passes(map, cell, level)));
                    (energies, passes)
                };
                (0..grid.len()).map(of).collect::<Vec<_>>()
            })
        };
        let (exact, fast) = (run(false, 4), run(true, 1));
        assert_eq!(fast, run(true, 4));
        let (mut loud, mut moved, mut counted) = (0, 0, 0);
        for ((exact, exact_passes), (fast, fast_passes)) in exact.iter().zip(&fast) {
            for (exact, fast) in exact.iter().zip(fast) {
                // As a mean over the hour, 40 dB(A).
                if *exact > 3_600.0 * 1e4 {
                    loud += 1;
                    let gap = 10.0 * libm::log10(fast / exact);
                    assert!(gap.abs() < 0.2, "{gap}");
                }
            }
            for (exact, fast) in exact_passes
                .iter()
                .flatten()
                .zip(fast_passes.iter().flatten())
            {
                counted += exact;
                moved += exact.abs_diff(*fast);
            }
        }
        assert!(loud > 1_000, "{loud}");
        assert!(
            counted > 10_000 && moved * 50 < counted,
            "{moved} of {counted}"
        );
    }

    #[test]
    fn a_map_smaller_than_a_block_is_computed() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(at, 1, 500);
        let terrain = Terrain::flat(&grid);
        let (a320, hours) = (&anp::aircraft()["A320-211"], hours([0, 0]));
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let flight = segments(&grid, &terrain, 0);
        exposure.add_all(1, &Progress::begin(""), |_| Some((a320, flight.clone())));
        for cell in (0..grid.len()).filter(|cell| grid.holds(*cell)) {
            assert!(exposure.energy(0, cell) > 0.0);
        }
    }

    /// What a thread needs for a flight to be added to an exposure, all empty.
    fn threads_own(exposure: &Exposure) -> (Walk, Walk, Sums) {
        let blocks = &exposure.tiers[0].blocks;
        (
            Walk::new(exposure.grid.len(), true),
            Walk::new(blocks.columns * blocks.rows, true),
            Sums::new(exposure),
        )
    }

    #[test]
    fn a_corner_has_the_air_of_its_own_ground() {
        let grid = grid(250);
        let terrain = hills(&grid);
        let (a320, hours) = (&anp::aircraft()["A320-211"], hours([0, 0]));
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let (mut walk, ..) = threads_own(&exposure);
        let flight = segments(&grid, &terrain, 0);
        exposure.start(&mut walk, a320, &flight);
        let gains = &walk.gains[0].1;
        let gain = gain(&gains.weather);
        for (i, tier) in exposure.tiers.iter().enumerate() {
            // From the south to the north, near the middle: each corner has cells around it.
            for row in 1..tier.blocks.rows {
                let of_row = tier.gains(i, row, gains);
                let column = tier.blocks.columns / 2;
                for (of_ground, grounds) in of_row.iter().zip(&tier.grounds) {
                    let ground = grounds[row * tier.nodes() + column];
                    // The sea is 45 m over the ellipsoid.
                    assert_eq!(of_ground[column], gain(f64::from(ground) - 45.0));
                }
            }
        }
    }

    #[test]
    fn a_block_is_near_as_soon_as_one_of_its_corners_is() {
        let grid = grid(250);
        let tier = &tiers(&grid, &Terrain::flat(&grid))[0];
        let expected = 5_000.0 + libm::hypot(1_000.0, 1_000.0);
        assert!((tier.to_centre(5_000.0) - expected).abs() < 1e-6);
    }

    #[test]
    fn the_two_grounds_of_a_corner_are_heard_apart_only_where_they_are_far_apart() {
        let grid = grid(250);
        // A plateau, whose ground is higher than the grounds of a flat row may be apart.
        let mut terrain = hills(&grid);
        for ground in terrain.ellipsoid.iter_mut().chain(&mut terrain.sea) {
            *ground += 400.0;
        }
        let (a320, hours) = (&anp::aircraft()["A320-211"], hours([0, 0]));
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let (mut walk, _, mut sums) = threads_own(&exposure);
        let flight = segments(&grid, &terrain, 0);
        let emitters = exposure.start(&mut walk, a320, &flight);
        let (tier, of_tier) = (&exposure.tiers[0], &mut sums.tiers[0]);
        // In the plain, 20 km south of the centre, then in the hills, 8 km north of it.
        for (row, is_flat) in [(0, true), (14, false)] {
            let gains = tier.gains(0, row, &walk.gains[0].1);
            of_tier.hear(tier, row, 8..12, emitters.last().unwrap(), gains);
            let [low, high] = &of_tier.lines[0].heard;
            for column in 8..12 {
                assert_eq!(low[0][column] == high[0][column], is_flat, "{row} {column}");
                assert_eq!(low[1][column] == high[1][column], is_flat, "{row} {column}");
            }
        }
    }

    #[test]
    fn a_block_follows_the_mean_of_its_four_corners() {
        let grid = grid(250);
        let terrain = Terrain::flat(&grid);
        let (a320, hours) = (&anp::aircraft()["A320-211"], hours([0, 0]));
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let (mut walk, mut blocks, mut sums) = threads_own(&exposure);
        let flight = segments(&grid, &terrain, 0);
        let emitters = exposure.start(&mut walk, a320, &flight);
        sums.reserve(&mut blocks, 1);
        let lines = &mut sums.tiers[0].lines;
        lines[0].heard[0][0][5..7].copy_from_slice(&[40.0, 50.0]);
        lines[1].heard[0][0][5..7].copy_from_slice(&[60.0, 90.0]);
        exposure.follow_blocks(&mut walk, &mut blocks, &mut sums, 4, 5..6, &emitters[0]);
        let block = 4 * exposure.tiers[0].blocks.columns + 5;
        assert_eq!(blocks.highest[block], 60.0);
    }

    #[test]
    fn no_pass_is_left_open_after_a_flight() {
        let grid = grid(250);
        let terrain = hills(&grid);
        let (a320, hours) = (&anp::aircraft()["A320-211"], hours([0, 0]));
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let (mut walk, mut blocks, mut sums) = threads_own(&exposure);
        let flight = segments(&grid, &terrain, 0);
        exposure.add_fast(&mut walk, &mut blocks, &mut sums, a320, &flight);
        assert!((0..grid.len()).any(|cell| exposure.passes(0, cell, 0) > 0));
        // Else it would go on with the next flight of the thread.
        assert!(
            blocks
                .highest
                .iter()
                .all(|level| *level == f32::NEG_INFINITY)
        );
    }

    #[test]
    fn levels_that_follow_the_ground_are_spread_as_they_are() {
        let grid = grid(250);
        let terrain = hills(&grid);
        let hours = hours([0, 0]);
        let exposure = Exposure::new(&grid, &terrain, &hours, 1, true);
        let (mut walk, mut blocks, mut sums) = threads_own(&exposure);
        walk.maps.push(0);
        walk.energies.push(vec![0.0; grid.len()]);
        // Heard near everywhere too, but fainter.
        walk.highest.fill(35.0);
        sums.reserve(&mut blocks, 1);
        // Linear with the ground alone: between the corners, each cell has what its own ground gives.
        let level = |ground: f32| 50.0 + ground / 50.0;
        for (tier, of_tier) in exposure.tiers.iter().zip(&mut sums.tiers) {
            let columns = tier.blocks.columns;
            for block in 0..columns * tier.blocks.rows {
                let first = block / columns * tier.nodes() + block % columns;
                // The south-west, the south-east, the north-west and the north-east.
                for (i, place) in [0, 1, tier.nodes(), tier.nodes() + 1].iter().enumerate() {
                    for ground in 0..2 {
                        let value = level(tier.grounds[ground][first + place]);
                        of_tier.levels[2 * i + ground][block] = value;
                        of_tier.energies[0][2 * i + ground][block] = energy(value);
                    }
                }
            }
        }
        for block in 0..blocks.highest.len() {
            exposure.end_pass_of_block(&mut walk, &mut blocks, &mut sums, block, true);
        }
        for cell in (0..grid.len()).filter(|cell| grid.holds(*cell)) {
            let expected = level(exposure.grounds[cell]);
            // Once by tier.
            let ratio = exposure.energy(0, cell) / (3.0 * f64::from(energy(expected)));
            assert!((ratio - 1.0).abs() < 1e-3, "{cell}: {ratio}");
            for (i, least) in super::super::LEVELS.iter().enumerate() {
                if (expected - least).abs() > 1e-3 {
                    let passes = u32::from(expected > *least);
                    assert_eq!(exposure.passes(0, cell, i), passes);
                }
            }
        }
    }

    #[test]
    fn a_block_is_spread_the_same_without_the_instructions_of_the_processor() {
        let cells: Vec<f32> = (0..64).map(|i| 400.0 + (i * 37 % 100) as f32).collect();
        let spread = Spread {
            step: 8,
            grounds: std::array::from_fn(|i| if i % 2 == 0 { 390.0 } else { 510.0 + i as f32 }),
            cells: &cells,
            columns: 8,
            first: 0,
            width: 8,
        };
        let values = [41.0, 42.5, 40.0, 41.1, 39.0, 40.2, 38.5, 40.9];
        let (mut levels, mut plain) = ([f32::NEG_INFINITY; 64], [f32::NEG_INFINITY; 64]);
        spread.add::<false>(values, &mut levels);
        spread.add_all::<false>(values, &mut plain);
        assert_eq!(levels, plain);
        // The first cell is at the first corner.
        let expected = 41.0 + 1.5 * (400.0 - 390.0) / (511.0 - 390.0);
        assert!((levels[0] - expected).abs() < 1e-3, "{}", levels[0]);
        let (mut energies, mut plain) = ([1.0; 64], [1.0; 64]);
        spread.add::<true>(values, &mut energies);
        spread.add_all::<true>(values, &mut plain);
        assert_eq!(energies, plain);
    }
}
