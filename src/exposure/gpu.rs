//! The sound computed by a graphics card (`docs/METHOD.md`, section 8), with the same bits as by the processor: `gpu.cl` has the
//! same operations. The processor finds the segments and which cells they reach; the card follows each flight at each cell.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rayon::prelude::*;

use super::{Exposure, FAINTEST, Gains, LEVELS, Lattice, REACH_M, SEPARATION, Walk};
use crate::anp::Aircraft;
use crate::card::{Buffer, Card, Kernel, Need, Plain};
use crate::grid::Grid;
use crate::maps::{MOST_SETS, energy_map};
use crate::noise::Source;
use crate::path::Segment;
use crate::progress::Progress;
use crate::time::Hour;
use crate::zone::Part;

/// The side of a tile, in cells: its cells are computed together, for the segments that reach one of them.
const SIDE: usize = 16;
/// The maps a flight may add energy to on the card. The rare one that crosses more is left to the processor.
const MAPS: usize = 4;
// The numbers below are chosen by us.

/// The card is given flights by packets of this many cells times segments, or of this many hours, and never computes more at
/// once: some hundredths of a second, for the screen to stay alive. Fewer in the tests, for them to be cut.
const PACKET: usize = if cfg!(test) { 1_000_000 } else { 200_000_000 };
const HOURS: usize = 4;
/// Or of this many rows of cells within reach of a segment, 64 MB.
const SPANS: usize = 1 << 23;
/// What the air adds is kept on the card for the last hours, in this many bytes; in the tests, for the current ones only.
/// A card of 2 GB may refuse 512 MiB at once: a GeForce 940MX gives 32 KiB less, a quarter of its memory.
const AIR: usize = if cfg!(test) { 1 } else { 500_000_000 };
/// The flights computed both ways, to check the card, before the others.
const CHECKED: usize = 16;

/// The program of the card.
const PROGRAM: &str = include_str!("gpu.cl");
/// What to do where a card that gave the right bits fails later.
const ELSE: &str = "computing the sound by the graphics card: --cpu does without it";

/// A flight whose segments are known.
type Flight<'a> = (&'a Aircraft, Vec<Segment>);

// As `gpu.cl` reads them.

#[repr(C)]
#[derive(Clone, Copy)]
struct Emission {
    source: [f32; 64],
    kind: u32,
    east: f32,
    from: f32,
    air: u32,
    slot: u32,
    pass_map: u32,
    first_row: u32,
    rows: u32,
    spans: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Span {
    first: u16,
    end: u16,
    north: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Tile {
    segments: u32,
    list: u32,
    count: u32,
    column: u32,
    row: u32,
    maps: [u32; MAPS],
}

// SAFETY: numbers only, of 4 bytes or two by two of 2: no gap.
unsafe impl Plain for Emission {}
unsafe impl Plain for Span {}
unsafe impl Plain for Tile {}

/// Flights ready for the card.
#[derive(Default)]
struct Packet {
    tiles: Vec<Tile>,
    /// By tile, its segments, counted from the first of the flight.
    list: Vec<u32>,
    segments: Vec<Emission>,
    spans: Vec<Span>,
    /// What the air adds, by hour: `Emission::air` counts them.
    airs: Vec<(Hour, Arc<Gains>)>,
}

impl Packet {
    fn is_full(&self) -> bool {
        self.list.len() * SIDE * SIDE >= PACKET
            || self.airs.len() >= HOURS
            || self.spans.len() >= SPANS
    }
}

/// The memory of the card for a packet, in the order of its fields.
struct Room<'a> {
    tiles: Buffer<'a>,
    list: Buffer<'a>,
    segments: Buffer<'a>,
    spans: Buffer<'a>,
}

/// The memory of the card: what it needs, and its own maps.
struct Board<'a> {
    card: &'a Card,
    kernel: Kernel<'a>,
    /// For the last packet sent, then for the one before, which the card may still compute.
    rooms: [Room<'a>; 2],
    /// Where the air of each hour of the packet is among the gains, and the hour that each place holds: as long as it is
    /// held here, no thread computes it again.
    airs: Buffer<'a>,
    gains: Buffer<'a>,
    held: Vec<Option<(Hour, Arc<Gains>)>>,
    worked: Duration,
    grounds: Buffer<'a>,
    energies: Buffer<'a>,
    passes: Buffer<'a>,
}

/// The memory of a card that a map may need, told before anything is computed: the number of flows is not known yet.
pub fn need(grid: &Grid) -> Need {
    /// The packets.
    const OTHERS: u64 = 500_000_000;
    let of = |bytes: usize| (bytes * MOST_SETS * grid.len()) as u64;
    let energies = of(energy_map(1, Part::Day) * size_of::<u64>());
    let passes = of(LEVELS.len() * size_of::<u32>());
    // A flight may last longer than the hours of a packet.
    let air = AIR.max(3 * HOURS * grid.len() * size_of::<f32>()) as u64;
    Need {
        all: energies + passes + air + OTHERS,
        largest: energies.max(air),
    }
}

/// Numbers written for `gpu.cl`: the shortest text that is read back the same.
fn listed(numbers: &[f32]) -> String {
    let texts: Vec<String> = numbers
        .iter()
        .map(|number| format!("{number:e}f"))
        .collect();
    texts.join(",")
}

/// What `gpu.cl` takes from the program, and how it is compiled: each operation rounded alone, to the nearest.
fn options(grid: &Grid) -> String {
    use std::f32::consts::{FRAC_PI_2, LN_2, LN_10, LOG10_2, LOG10_E};
    let mut options = "-cl-std=CL1.2 -cl-fp32-correctly-rounded-divide-sqrt".to_owned();
    let mut define = |name: &str, value: String| {
        write!(options, " -D{name}={value}").expect("a text takes all that is written");
    };
    for (name, value) in [
        ("SIDE", SIDE),
        ("MAPS", MAPS),
        ("LEVEL_COUNT", LEVELS.len()),
        ("CELLS", grid.len()),
        ("COLUMNS", grid.columns),
        ("ROWS", grid.rows),
    ] {
        define(name, format!("{value}u"));
    }
    for (name, value) in [
        ("SIDE_M", grid.side as f32),
        ("SEPARATION", SEPARATION),
        ("FAINTEST", FAINTEST),
        ("LOG10_2", LOG10_2),
        ("LOG10_E", LOG10_E),
        ("PER_LN_2", 1.0 / LN_2),
        ("HALF_PI", FRAC_PI_2),
        ("PER_DB", LN_10 / 10.0),
        ("DEGREES", 1.0_f32.to_degrees()),
    ] {
        define(name, listed(&[value]));
    }
    define("DEGREES_D", format!("{:e}", 1.0_f64.to_degrees()));
    define("RADIANS_D", format!("{:e}", 1.0_f64.to_radians()));
    define("LOGS_OF", listed(&Source::changes()));
    define("LEVELS_OF", listed(&LEVELS));
    options
}

impl<'a> Room<'a> {
    fn new(card: &'a Card) -> Result<Self> {
        Ok(Self {
            tiles: card.buffer::<Tile>(0)?,
            list: card.buffer::<u32>(0)?,
            segments: card.buffer::<Emission>(0)?,
            spans: card.buffer::<Span>(0)?,
        })
    }

    fn send(&mut self, card: &'a Card, packet: &Packet) -> Result<()> {
        send(card, &mut self.tiles, &packet.tiles)?;
        send(card, &mut self.list, &packet.list)?;
        send(card, &mut self.segments, &packet.segments)?;
        send(card, &mut self.spans, &packet.spans)
    }
}

impl<'a> Board<'a> {
    fn new(card: &'a Card, program: &str, exposure: &Exposure) -> Result<Self> {
        let cells = exposure.grid.len();
        let board = Self {
            card,
            kernel: card.kernel(program, c"add_tiles", &options(exposure.grid))?,
            rooms: [Room::new(card)?, Room::new(card)?],
            airs: card.buffer::<u32>(0)?,
            gains: card.buffer::<f32>(0)?,
            held: Vec::new(),
            worked: Duration::ZERO,
            grounds: card.buffer::<f32>(cells)?,
            energies: card.buffer::<u64>(exposure.energies.len())?,
            passes: card.buffer::<u32>(exposure.passes.len())?,
        };
        board.grounds.write(0, &exposure.grounds[..cells])?;
        board.clear()?;
        Ok(board)
    }

    fn clear(&self) -> Result<()> {
        self.energies.clear()?;
        self.passes.clear()
    }

    /// Computes a packet, without waiting for its end.
    fn add(&mut self, exposure: &Exposure, packet: &Packet) -> Result<()> {
        if packet.tiles.is_empty() {
            return Ok(());
        }
        // The largest part is sent while the card computes the packet before; the rest is what that one uses.
        self.rooms.swap(0, 1);
        let sent = self.rooms[0].send(self.card, packet);
        // A failure of the computation comes first: that of the writes may only follow from it.
        self.worked += self.kernel.finish()?;
        sent?;
        let airs = self.hold(exposure, &packet.airs)?;
        send(self.card, &mut self.airs, &airs)?;
        let room = &self.rooms[0];
        let arguments = [
            &room.tiles,
            &room.list,
            &room.segments,
            &room.spans,
            &self.airs,
            &self.grounds,
            &self.gains,
            &self.energies,
            &self.passes,
        ];
        let (mut first, mut work) = (0, 0);
        for (i, tile) in packet.tiles.iter().enumerate() {
            work += tile.count as usize * SIDE * SIDE;
            if work >= PACKET || i + 1 == packet.tiles.len() {
                self.kernel.run(&arguments, first..i + 1, SIDE)?;
                (first, work) = (i + 1, 0);
            }
        }
        Ok(())
    }

    /// Where the gains of some hours are on the card, once those it lacks are sent there.
    fn hold(&mut self, exposure: &Exposure, airs: &[(Hour, Arc<Gains>)]) -> Result<Vec<u32>> {
        let cells = exposure.grid.len();
        if airs.len() > self.held.len() {
            let kept = AIR / (cells * size_of::<f32>());
            let places = kept.min(exposure.hours.len()).max(airs.len());
            // The former one goes first.
            self.gains = self.card.buffer::<f32>(0)?;
            self.gains = self.card.buffer::<f32>(places * cells)?;
            self.held = vec![None; places];
        }
        let hour_at = |held: &Option<(Hour, Arc<Gains>)>| held.as_ref().map(|(hour, _)| *hour);
        let is_wanted = |hour: Option<Hour>| airs.iter().any(|(wanted, _)| Some(*wanted) == hour);
        let mut places = Vec::with_capacity(airs.len());
        for (hour, gains) in airs {
            let known = self
                .held
                .iter()
                .position(|held| hour_at(held) == Some(*hour));
            let place = if let Some(known) = known {
                known
            } else {
                // The flights come in the order of time: the oldest hour serves no more.
                let free = (0..self.held.len()).filter(|i| !is_wanted(hour_at(&self.held[*i])));
                let oldest = free.min_by_key(|i| hour_at(&self.held[*i]));
                let place = oldest.expect("as many places as hours");
                let columns = exposure.grid.columns;
                let rows =
                    (0..exposure.grid.rows).map(|row| &exposure.gains_of(gains, row)[..columns]);
                self.gains
                    .write(place * cells, &rows.collect::<Vec<_>>().concat())?;
                self.held[place] = Some((*hour, gains.clone()));
                place
            };
            places.push(place as u32);
        }
        Ok(places)
    }

    /// Gives every sum of the card with that of the processor for the same map and cell.
    fn with_sums(
        &mut self,
        exposure: &Exposure,
        energy: impl Fn(&AtomicU64, u64) + Sync,
        pass: impl Fn(&AtomicU32, u32) + Sync,
    ) -> Result<()> {
        /// Read at once: the memory needs no room for all of them again.
        const PART: usize = 1 << 22;
        self.worked += self.kernel.finish()?;
        for (i, sums) in exposure.energies.chunks(PART).enumerate() {
            let mut read = vec![0; sums.len()];
            self.energies.read(i * PART, &mut read)?;
            sums.par_iter()
                .zip(read)
                .for_each(|(sum, read)| energy(sum, read));
        }
        for (i, sums) in exposure.passes.chunks(PART).enumerate() {
            let mut read = vec![0; sums.len()];
            self.passes.read(i * PART, &mut read)?;
            sums.par_iter()
                .zip(read)
                .for_each(|(sum, read)| pass(sum, read));
        }
        Ok(())
    }
}

/// Writes numbers in a buffer, or in a larger one if it is too small.
fn send<'a, T: Plain>(card: &'a Card, buffer: &mut Buffer<'a>, numbers: &[T]) -> Result<()> {
    if !buffer.holds::<T>(numbers.len()) {
        // Half as much again, not to begin again for each packet a little larger.
        *buffer = card.buffer::<T>(numbers.len() * 3 / 2)?;
    }
    buffer.write(0, numbers)
}

impl<'a> Exposure<'a> {
    /// Adds flights, as `add_all`, by a card. Some are first computed by the processor too: if the card fails, or if a bit of
    /// theirs differs, the processor computes them all, unless this card was asked for.
    pub fn add_all_by(
        &self,
        card: &Card,
        flights: usize,
        progress: &Progress,
        segments: impl Fn(usize) -> Option<Flight<'a>> + Sync,
    ) -> Result<()> {
        self.add_all_with(PROGRAM, card, flights, progress, segments)
    }

    fn add_all_with(
        &self,
        program: &str,
        card: &Card,
        flights: usize,
        progress: &Progress,
        segments: impl Fn(usize) -> Option<Flight<'a>> + Sync,
    ) -> Result<()> {
        let tiles = self.tiles();
        // Spread over the period, those that make some sound: by large steps, then between.
        let step = flights.div_ceil(CHECKED).max(1);
        let spread = (0..step).flat_map(|first| (first..flights).step_by(step));
        let (mut both, mut packets) = (Vec::new(), Vec::new());
        let (mut others, mut done) = (Vec::new(), BTreeSet::new());
        for flight in spread {
            if both.len() == CHECKED {
                break;
            }
            done.insert(flight);
            let Some((aircraft, segments)) = segments(flight) else {
                continue;
            };
            let mut packet = Packet::default();
            if !self.pack(&tiles, aircraft, &segments, &mut packet) {
                others.push((aircraft, segments));
            } else if !packet.tiles.is_empty() {
                both.push((aircraft, segments));
                packets.push(packet);
            }
        }
        self.add_all(both.len(), progress, |i| Some(both[i].clone()));
        let checked = self.checked(card, program, &packets);
        self.add_all(others.len(), progress, |i| Some(others[i].clone()));
        let mut board = match checked {
            Ok(board) => board,
            Err(error) if card.is_wanted => return Err(error),
            Err(error) => {
                eprintln!("WARNING: {error:#}. The processor computes the sound instead.");
                let left = |i: usize| if done.contains(&i) { None } else { segments(i) };
                self.add_all(flights, progress, left);
                return Ok(());
            }
        };

        // The time left is counted from here.
        let progress =
            Progress::begin("  the card gives the bits of the processor: on to all the flights");
        let next = AtomicUsize::new(0);
        let start = Instant::now();
        let (full, packets) = sync_channel::<Packet>(2);
        std::thread::scope(|scope| {
            // Its end, even by a failure, is seen by the threads that give it packets.
            let work = scope.spawn(|| {
                let board = &mut board;
                packets
                    .into_iter()
                    .try_for_each(|packet| board.add(self, &packet))
            });
            rayon::broadcast(|_| {
                let mut packet = Packet::default();
                let mut walk = None;
                loop {
                    let flight = next.fetch_add(1, Relaxed);
                    if flight >= flights {
                        break;
                    }
                    progress.tell(flight as f64 / flights as f64);
                    if done.contains(&flight) {
                        continue;
                    }
                    let Some((aircraft, segments)) = segments(flight) else {
                        continue;
                    };
                    if !self.pack(&tiles, aircraft, &segments, &mut packet) {
                        let walk = walk.get_or_insert_with(|| Walk::new(self.grid.len(), false));
                        self.add(walk, aircraft, &segments);
                    }
                    if packet.is_full() && full.send(std::mem::take(&mut packet)).is_err() {
                        return;
                    }
                }
                // Refused only if the card failed, which is told below.
                let _ = full.send(packet);
            });
            drop(full);
            work.join().expect("the thread of the card does not panic")
        })
        .context(ELSE)?;
        board
            .with_sums(
                self,
                |sum, read| _ = sum.fetch_add(read, Relaxed),
                |sum, read| _ = sum.fetch_add(read, Relaxed),
            )
            .context(ELSE)?;
        println!(
            "  the card worked {:.0} % of the time",
            100.0 * board.worked.as_secs_f64() / start.elapsed().as_secs_f64()
        );
        Ok(())
    }

    /// Makes a card ready, once it gave for some packets the same bits as the processor, which has added them here.
    fn checked<'b>(&self, card: &'b Card, program: &str, packets: &[Packet]) -> Result<Board<'b>> {
        let mut board = Board::new(card, program, self)?;
        for packet in packets {
            board.add(self, packet)?;
        }
        let differ = AtomicUsize::new(0);
        let compare = |is_same: bool| {
            if !is_same {
                differ.fetch_add(1, Relaxed);
            }
        };
        board.with_sums(
            self,
            |sum, read| compare(sum.load(Relaxed) == read),
            |sum, read| compare(sum.load(Relaxed) == read),
        )?;
        let differ = differ.into_inner();
        ensure!(
            differ == 0,
            "{} does not compute the same as the processor: {differ} values differ",
            card.name
        );
        // The processor keeps them.
        board.clear()?;
        board.worked = Duration::ZERO;
        Ok(board)
    }

    fn tiles(&self) -> Lattice {
        Lattice {
            origin: self.grid.origin,
            side: self.grid.side * SIDE as f64,
            columns: self.grid.columns.div_ceil(SIDE),
            rows: self.grid.rows.div_ceil(SIDE),
        }
    }

    /// Adds a flight to a packet, unless it goes into more maps than the card follows: then tells it by `false`.
    fn pack(
        &self,
        tiles: &Lattice,
        aircraft: &Aircraft,
        segments: &[Segment],
        packet: &mut Packet,
    ) -> bool {
        let mut maps = Vec::new();
        let known = packet.airs.len();
        let emitters = self.emitters(&mut maps, &mut packet.airs, aircraft, segments);
        if maps.len() > MAPS {
            packet.airs.truncate(known);
            return false;
        }
        // The threads share the rows of a new hour.
        let rows = self.grid.rows;
        for (_, gains) in &packet.airs[known..] {
            if let Some(thread) = rayon::current_thread_index() {
                // They all come here: each begins at another row.
                let shift = thread * rows / rayon::current_num_threads();
                (0..rows).for_each(|row| _ = self.gains_of(gains, (row + shift) % rows));
            } else {
                // For the flights that check the card, only the main thread does.
                (0..rows)
                    .into_par_iter()
                    .for_each(|row| _ = self.gains_of(gains, row));
            }
        }
        let first = packet.segments.len() as u32;
        // The tiles where a pass may be heard, and those that a segment reaches: at least all of them.
        let mut heard = vec![false; tiles.columns * tiles.rows];
        for emitter in &emitters {
            let gains = &packet.airs[emitter.gains].1;
            if let Some(reach) = self.reach(emitter, gains, f64::from(FAINTEST)) {
                tiles.each_near(emitter.segment, reach, |tile| heard[tile] = true);
            }
        }
        if !heard.contains(&true) {
            return true;
        }
        let mut reached = Vec::new();
        for emitter in &emitters {
            let segment = emitter.segment;
            let (index, before) = (packet.segments.len() as u32 - first, reached.len());
            // The rows of tiles where it serves.
            let mut lines = tiles.rows..0;
            tiles.each_near(segment, REACH_M, |tile| {
                if heard[tile] {
                    reached.push((tile as u32, index));
                    let line = tile / tiles.columns;
                    lines = lines.start.min(line)..lines.end.max(line + 1);
                }
            });
            if reached.len() == before {
                continue;
            }
            let start = &segment.places[0];
            let rows = self.cells.rows(segment, REACH_M);
            let rows = rows.start.max(lines.start * SIDE)..rows.end.min(lines.end * SIDE);
            let (source, kind) = emitter.source.packed();
            packet.segments.push(Emission {
                source,
                kind,
                east: (self.grid.centre_at(0, 0).east - start.at.east) as f32,
                from: start.altitude as f32,
                air: emitter.gains as u32,
                slot: emitter.slot as u32,
                pass_map: emitter.pass_map,
                first_row: rows.start as u32,
                rows: rows.len() as u32,
                spans: packet.spans.len() as u32,
            });
            let near = self.cells(segment, REACH_M);
            packet.spans.extend(rows.map(|row| {
                let Range { start: from, end } = near(row);
                let before = row * self.grid.columns;
                // Where no cell is within reach, the end may come before the beginning.
                let column = |cell: usize| (cell - before) as u16;
                Span {
                    first: column(from),
                    end: column(end),
                    north: (self.grid.centre_at(row, 0).north - start.at.north) as f32,
                }
            }));
        }
        // By tile, in the order of the segments.
        let mut counts = vec![0_u32; heard.len()];
        for (tile, _) in &reached {
            counts[*tile as usize] += 1;
        }
        let maps = std::array::from_fn(|i| maps.get(i).map_or(0, |map| *map as u32));
        let mut next = packet.list.len() as u32;
        for (tile, count) in counts
            .iter_mut()
            .enumerate()
            .filter(|(_, count)| **count > 0)
        {
            packet.tiles.push(Tile {
                segments: first,
                list: next,
                count: *count,
                column: (tile % tiles.columns) as u32,
                row: (tile / tiles.columns) as u32,
                maps,
            });
            // From here on, where its next segment goes.
            next += std::mem::replace(count, next);
        }
        packet.list.resize(next as usize, 0);
        for (tile, index) in reached {
            let place = &mut counts[tile as usize];
            packet.list[*place as usize] = index;
            *place += 1;
        }
        true
    }
}

impl Lattice {
    /// Every square that a place within a distance of a segment along the ground, in metres, may be in, and some more.
    fn each_near(&self, segment: &Segment, reach: f64, mut each: impl FnMut(usize)) {
        // Its centre is no further than half a diagonal more.
        let reach = reach + self.side * std::f64::consts::FRAC_1_SQRT_2;
        let near = self.columns(segment, reach);
        for row in self.rows(segment, reach) {
            for column in near(row) {
                each(row * self.columns + column);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::HourOf;
    use super::super::tests::segments;
    use super::*;
    use crate::air::Weather;
    use crate::anp;
    use crate::path::Run;
    use crate::place::LatLon;
    use crate::source::tests::STILL;
    use crate::terrain::Terrain;

    /// Hills, of up to 600 m.
    fn hills(grid: &Grid) -> Terrain {
        let ground = |cell| {
            let at = grid.centre_of(cell);
            300.0 * (1.0 + libm::sin(at.east / 1_500.0) * libm::cos(at.north / 2_300.0))
        };
        let ellipsoid: Vec<f64> = (0..grid.len()).map(ground).collect();
        Terrain {
            sea: ellipsoid.iter().map(|ground| ground - 45.0).collect(),
            highest: ellipsoid.iter().copied().fold(f64::MIN, f64::max),
            ellipsoid,
        }
    }

    /// Eight hours, each with its air and its maps.
    fn hours() -> BTreeMap<Hour, HourOf> {
        let hour = |i: i64| {
            let weather = Weather {
                pressure: 1_013.0 - 10.0 * i as f64,
                ..STILL
            };
            (Hour(i), HourOf::new(weather, i as usize, i as usize % 3))
        };
        (0..8).map(hour).collect()
    }

    /// The segments of a departure, made of every kind there is.
    fn varied(grid: &Grid, terrain: &Terrain, late: i64, seed: &mut u64) -> Vec<Segment> {
        let mut random = || {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (*seed >> 40) as f64 / (1_u64 << 24) as f64
        };
        let mut all = segments(grid, terrain, late);
        for segment in &mut all {
            let kind = (random() * 8.0) as u32;
            let places = &mut segment.places;
            for place in places.iter_mut() {
                place.at = grid.centre.moved((1.0, 0.0), 16_000.0 * (random() - 0.5));
                place.at = place.at.moved((0.0, 1.0), 16_000.0 * (random() - 0.5));
                place.altitude = 5_000.0 * random();
            }
            segment.run = None;
            match kind {
                0 => places[1].at = places[0].at,
                1 => places[1] = places[0],
                2 => places[1].altitude = places[0].altitude,
                3 | 4 => {
                    segment.run = Some(if kind == 3 {
                        Run::TakeOff
                    } else {
                        Run::Landing
                    });
                    // As on a runway.
                    let way = (random() - 0.5, random() - 0.5);
                    places[1].at = places[0].at.moved(way, 1_000.0);
                    places[1].altitude = places[0].altitude;
                }
                _ => {}
            }
            segment.bank = if random() < 0.5 { 0.0 } else { random() - 0.5 };
        }
        all
    }

    /// The card of the computer, if it has one.
    fn card(grid: &Grid) -> Option<Card> {
        match Card::open(None, &need(grid)) {
            Ok(card) => Some(card),
            // Not every computer has one. A mutation pass asks for it: without it, a card made unusable would go unseen.
            Err(error) if std::env::var_os("OVERFLIGHT_TEST_CARD").is_some() => {
                panic!("{error:#}")
            }
            Err(error) => {
                eprintln!("NOT TESTED: {error:#}");
                None
            }
        }
    }

    #[test]
    fn the_memory_needed_is_that_of_the_maps_the_air_and_the_packets() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(at, 12, 250);
        let cells = grid.len() as u64;
        // By cell and by set of maps: three energies of 8 bytes, and passes of 4 bytes from five levels.
        let (energies, passes) = (24 * cells * MOST_SETS as u64, 20 * cells * MOST_SETS as u64);
        // What the air adds in 12 hours, by numbers of 4 bytes.
        let air = 48 * cells;
        let need = need(&grid);
        assert_eq!(need.all, energies + passes + air + 500_000_000);
        assert_eq!(need.largest, energies);
    }

    #[test]
    fn a_packet_is_full_by_its_work_its_hours_or_its_rows() {
        assert!(!Packet::default().is_full());
        // Each item of the list is a tile of 256 cells.
        for (count, is_full) in [(3_906, false), (3_907, true)] {
            let list = vec![0; count];
            let packet = Packet {
                list,
                ..Packet::default()
            };
            assert_eq!(packet.is_full(), is_full, "{count}");
        }
        let gains = Arc::new(Gains {
            weather: STILL,
            cells: Vec::new(),
            most: 0.0,
            corners: Vec::new(),
        });
        for (count, is_full) in [(HOURS - 1, false), (HOURS, true)] {
            let airs = vec![(Hour(0), gains.clone()); count];
            let packet = Packet {
                airs,
                ..Packet::default()
            };
            assert_eq!(packet.is_full(), is_full, "{count}");
        }
        let row = Span {
            first: 0,
            end: 0,
            north: 0.0,
        };
        for (count, is_full) in [(SPANS - 1, false), (SPANS, true)] {
            let spans = vec![row; count];
            let packet = Packet {
                spans,
                ..Packet::default()
            };
            assert_eq!(packet.is_full(), is_full, "{count}");
        }
    }

    #[test]
    fn the_card_gives_the_same_bits_as_the_processor() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let grid = Grid::new(at, 12, 250);
        let Some(card) = card(&grid) else { return };
        let need = need(&grid);
        for (all, largest) in [(u64::MAX, need.largest), (need.all, u64::MAX)] {
            let refused = Card::open(None, &Need { all, largest }).err();
            assert!(refused.unwrap().to_string().contains("may lack the memory"));
        }
        let terrain = hills(&grid);
        let hours = hours();
        let aircraft = anp::aircraft();
        let mut seed = 1;
        // A jet with its engines under the wings, one with them at the tail, and a propeller.
        let mut flights: Vec<Flight> = Vec::new();
        for (i, name) in (0..24).zip(["A320-211", "717200", "DHC6"].iter().cycle()) {
            let late = i * 1_050_000;
            flights.push((&aircraft[*name], segments(&grid, &terrain, late)));
            flights.push((&aircraft[*name], varied(&grid, &terrain, late, &mut seed)));
        }
        // One over six hours, whose maps are too many for the card.
        let long = (0..6).flat_map(|i| segments(&grid, &terrain, i * 3_600_000));
        flights.insert(33, (&aircraft["A320-211"], long.collect()));
        let exposure = || Exposure::new(&grid, &terrain, &hours, 3, false);
        let sums = |exposure: &Exposure| {
            let energies = exposure.energies.iter().map(|sum| sum.load(Relaxed));
            let passes = exposure.passes.iter().map(|sum| sum.load(Relaxed));
            (energies.collect::<Vec<_>>(), passes.collect::<Vec<_>>())
        };
        let progress = Progress::begin("");
        let by_processor = exposure();
        by_processor.add_all(flights.len(), &progress, |i| Some(flights[i].clone()));
        let expected = sums(&by_processor);
        assert!(expected.0.iter().filter(|energy| **energy > 0).count() > 10_000);
        assert!(expected.1.iter().sum::<u32>() > 10_000);
        // As one asked for: without that, the processor would make up for a card that fails, and nothing would show.
        let mut card = card;
        card.is_wanted = true;
        let by_card = exposure();
        by_card
            .add_all_by(&card, flights.len(), &progress, |i| {
                Some(flights[i].clone())
            })
            .unwrap();
        assert!(sums(&by_card) == expected);

        // A card that computes wrongly is seen: the processor does it all, unless this card was asked for.
        let wrong = PROGRAM.replace("0.0229f", "0.0228f");
        assert_ne!(wrong, PROGRAM);
        for is_wanted in [false, true] {
            card.is_wanted = is_wanted;
            let refused = exposure();
            let added = refused.add_all_with(&wrong, &card, flights.len(), &progress, |i| {
                Some(flights[i].clone())
            });
            assert_eq!(added.is_err(), is_wanted);
            assert!(is_wanted || sums(&refused) == expected);
        }
    }

    #[test]
    fn the_card_agrees_on_maps_and_flights_of_every_extent() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let aircraft = anp::aircraft();
        let agree = |grid: &Grid, sets: usize, flights: &[Flight]| {
            let Some(mut card) = card(grid) else { return };
            card.is_wanted = true;
            let terrain = Terrain::flat(grid);
            // In the last sets, which are read last.
            let hour = |i: usize| {
                let set = sets - 1 - i % sets;
                let map = energy_map(set, Part::Day);
                (Hour(i as i64), HourOf::new(STILL, map, set))
            };
            let hours = (0..4).map(hour).collect();
            let [by_processor, by_card] =
                [0, 1].map(|_| Exposure::new(grid, &terrain, &hours, sets, false));
            let progress = Progress::begin("");
            by_processor.add_all(flights.len(), &progress, |i| Some(flights[i].clone()));
            by_card
                .add_all_by(&card, flights.len(), &progress, |i| {
                    Some(flights[i].clone())
                })
                .unwrap();
            let mut heard = 0;
            for (a, b) in by_processor.energies.iter().zip(&by_card.energies) {
                heard += usize::from(a.load(Relaxed) > 0);
                assert_eq!(a.load(Relaxed), b.load(Relaxed));
            }
            for (a, b) in by_processor.passes.iter().zip(&by_card.passes) {
                assert_eq!(a.load(Relaxed), b.load(Relaxed));
            }
            assert!(heard > 0);
        };

        // A map of a single tile.
        let small = Grid::new(at, 1, 250);
        let flight = segments(&small, &Terrain::flat(&small), 0);
        agree(&small, 1, &[(&aircraft["A320-211"], flight)]);

        // Maps too many to be read at once. Each flight is over four hours, enough to fill a packet by itself, and there are
        // more of them than those that check the card.
        let grid = Grid::new(at, 12, 250);
        let over = (0..4).flat_map(|i| segments(&grid, &Terrain::flat(&grid), i * 3_600_000));
        let over: Vec<Segment> = over.collect();
        let flights: Vec<Flight> = (0..CHECKED + 4)
            .map(|_| (&aircraft["A320-211"], over.clone()))
            .collect();
        agree(&grid, 150, &flights);

        // A quiet aircraft in the north-west of a wide map, unheard in most of the tiles.
        let wide = Grid::new(at, 30, 500);
        let mut quiet = segments(&wide, &Terrain::flat(&wide), 0);
        for place in quiet.iter_mut().flat_map(|segment| &mut segment.places) {
            place.at = place.at.moved((-1.0, 0.0), 14_000.0);
            place.at = place.at.moved((0.0, 1.0), 18_000.0);
        }
        agree(&wide, 1, &[(&aircraft["DHC6"], quiet)]);
    }

    #[test]
    fn a_number_is_read_back_the_same() {
        for number in [1.0 / 3.0, 1e-7, 57.295_78, 4.0_f32.to_degrees()] {
            let text = listed(&[number]);
            assert_eq!(text.trim_end_matches('f').parse::<f32>().unwrap(), number);
        }
        assert_eq!(listed(&[50.0, 0.1]), "5e1f,1e-1f");
    }
}
