//! Reading the archive of a day: a tar cut in several files, which holds one compressed trace for each aircraft, and the
//! heatmaps, where all of them are seen together.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use libdeflater::{CompressionLvl, Compressor, Decompressor};
use rayon::prelude::*;

const BLOCK: usize = 512;
/// Beside the archive of a day, what it holds. A change of its format, or of the files kept by `Contents::add`, needs another
/// name: the older ones would still be believed.
const INDEX: &str = "index.gz";
/// The headers of an archive are read from this many places at once, for the disk to serve many small reads together. Chosen
/// by us: from one place, those of a day take 13 s on a SATA solid-state disk; from 32, 1 s.
const PIECES: u64 = 32;

/// The files of an archive, as if they were one.
struct Parts(Vec<(File, u64)>);

impl Parts {
    fn open(paths: &[PathBuf]) -> std::io::Result<Self> {
        let open = |path| {
            let file = File::open(path)?;
            let size = file.metadata()?.len();
            Ok((file, size))
        };
        paths.iter().map(open).collect::<Result<_, _>>().map(Self)
    }

    /// Tells the system that small reads will come from anywhere: it does not read what follows them. Only advice, given
    /// on Linux alone: nothing depends on it but the time.
    fn expect_small_reads(&self) {
        #[cfg(target_os = "linux")]
        for (file, _) in &self.0 {
            use std::os::fd::AsRawFd;
            unsafe extern "C" {
                fn posix_fadvise64(file: i32, from: i64, length: i64, advice: i32) -> i32;
            }
            const RANDOM: i32 = 1;
            // SAFETY: the file is open; a length of 0 goes to its end.
            unsafe { posix_fadvise64(file.as_raw_fd(), 0, 0, RANDOM) };
        }
    }

    fn size(&self) -> u64 {
        self.0.iter().map(|(_, size)| size).sum()
    }

    /// Fills `buffer` with what is from `at` on, which may go over several files.
    fn read(&mut self, mut at: u64, mut buffer: &mut [u8]) -> std::io::Result<()> {
        for (file, size) in &mut self.0 {
            if at >= *size {
                at -= *size;
                continue;
            }
            let here = (*size - at).min(buffer.len() as u64) as usize;
            let (now, after) = buffer.split_at_mut(here);
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(now)?;
            (at, buffer) = (0, after);
        }
        if buffer.is_empty() {
            return Ok(());
        }
        Err(ErrorKind::UnexpectedEof.into())
    }
}

/// Where a compressed file is in an archive. A month holds two million of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    at: u64,
    size: u32,
    /// The address of the aircraft of a trace, or the half hour of a heatmap.
    pub key: u32,
}

/// An archive, and where its files are.
pub struct Archive {
    paths: Vec<PathBuf>,
    pub contents: Contents,
}

/// The files of an archive, or of a piece of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contents {
    /// One for each address of ICAO.
    pub traces: Vec<Entry>,
    /// Before the traces or after them, in any order.
    pub heatmaps: Vec<Entry>,
}

impl Contents {
    /// Adds the file of the header at `at`, and tells where the next header is; `None` where the archive ends.
    fn add(&mut self, header: &[u8; BLOCK], at: u64) -> Result<Option<u64>> {
        // Two empty blocks end the archive; one is enough to know it.
        if header.iter().all(|byte| *byte == 0) {
            return Ok(None);
        }
        let size = size_of(header).context("the archive is damaged")?;
        let at = at + BLOCK as u64;
        let name = header[..100].split(|byte| *byte == 0).next();
        let name = String::from_utf8_lossy(name.unwrap_or_default());
        let entry = |key| -> Result<Entry> {
            let size = size.try_into().context("the archive is damaged")?;
            Ok(Entry { at, size, key })
        };
        if name.contains("/traces/") && name.ends_with(".json") {
            let (_, address) = name.rsplit_once('_').unwrap_or_default();
            let address = address.trim_end_matches(".json");
            // An address that is not one of ICAO.
            if !address.starts_with('~') {
                let address = u32::from_str_radix(address, 16)
                    .ok()
                    .filter(|_| address.len() == 6)
                    .with_context(|| format!("the trace {name} names no address"))?;
                self.traces.push(entry(address)?);
            }
        } else if let Some((_, half_hour)) = name.split_once("/heatmap/")
            && let Some(half_hour) = half_hour.strip_suffix(".bin.ttf")
            && let Ok(half_hour) = half_hour.parse()
        {
            self.heatmaps.push(entry(half_hour)?);
        }
        Ok(Some(at + size.next_multiple_of(BLOCK as u64)))
    }

    fn check(&self) -> Result<()> {
        let mut addresses = BTreeSet::new();
        for Entry { key, .. } in &self.traces {
            if !addresses.insert(key) {
                bail!("the address {key:06x} has two traces");
            }
        }
        Ok(())
    }

    /// Keeps them for the next runs, with the size of the archive. Compressed for its sum, which tells a damaged index.
    /// Without them the next run is only slower: a failure does not stop this one.
    fn write(&self, folder: &Path, size: u64) {
        let mut plain = Vec::new();
        plain.extend(size.to_le_bytes());
        plain.extend((self.traces.len() as u64).to_le_bytes());
        for entry in self.traces.iter().chain(&self.heatmaps) {
            plain.extend(entry.at.to_le_bytes());
            plain.extend(entry.size.to_le_bytes());
            plain.extend(entry.key.to_le_bytes());
        }
        let mut gzip = Compressor::new(CompressionLvl::fastest());
        let mut file = vec![0; gzip.gzip_compress_bound(plain.len())];
        let length = gzip
            .gzip_compress(&plain, &mut file)
            .expect("the room asked for is enough");
        let path = folder.join(INDEX);
        // Another run may write the same one.
        let part = path.with_extension(format!("{}.part", std::process::id()));
        let written =
            std::fs::write(&part, &file[..length]).and_then(|()| std::fs::rename(&part, &path));
        if let Err(error) = written {
            _ = std::fs::remove_file(&part);
            println!("  WARNING: {} is not kept: {error}", path.display());
        }
    }

    /// Those kept by an earlier run; `None` if there are none, or not of an archive of this size.
    fn kept(folder: &Path, size: u64) -> Option<Self> {
        let file = std::fs::read(folder.join(INDEX)).ok()?;
        let mut plain = Vec::new();
        let plain = decompressed(&mut Decompressor::new(), &file, &mut plain)?;
        let (numbers, _) = plain.as_chunks::<8>();
        let mut numbers = numbers.iter().map(|bytes| u64::from_le_bytes(*bytes));
        if numbers.next()? != size {
            return None;
        }
        let count: usize = numbers.next()?.try_into().ok()?;
        let mut traces = Vec::new();
        while let (Some(at), Some(both)) = (numbers.next(), numbers.next()) {
            traces.push(Entry {
                at,
                size: both as u32,
                key: (both >> 32) as u32,
            });
        }
        if count > traces.len() {
            return None;
        }
        let heatmaps = traces.split_off(count);
        Some(Self { traces, heatmaps })
    }
}

/// Removes the index of an archive about to change: a part replaced by another of the same size would not be noticed.
pub fn forget_index(folder: &Path) -> Result<()> {
    let path = folder.join(INDEX);
    match std::fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| path.display().to_string())
        }
        _ => Ok(()),
    }
}

/// The contents of an archive that goes by from its beginning, as it is downloaded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Follower {
    contents: Contents,
    /// How much went by.
    seen: u64,
    /// Where the next header is.
    next: u64,
    /// What went by of this header.
    header: Vec<u8>,
    /// Whether the archive ended there, rightly or on what is not a header.
    end: Option<Result<(), ()>>,
}

impl Follower {
    pub fn follow(&mut self, mut bytes: &[u8]) {
        while self.end.is_none() && !bytes.is_empty() {
            let is_header = self.seen >= self.next;
            let wanted = if is_header {
                (BLOCK - self.header.len()) as u64
            } else {
                self.next - self.seen
            };
            let (now, after) = bytes.split_at(wanted.min(bytes.len() as u64) as usize);
            (self.seen, bytes) = (self.seen + now.len() as u64, after);
            if is_header {
                self.header.extend(now);
            }
            if let Ok(header) = self.header.as_slice().try_into() {
                match self.contents.add(header, self.next) {
                    Ok(Some(next)) => self.next = next,
                    Ok(None) => self.end = Some(Ok(())),
                    Err(_) => self.end = Some(Err(())),
                }
                self.header.clear();
            }
        }
        self.seen += bytes.len() as u64;
    }

    /// Keeps the contents for the next runs, beside the archive. Those of an archive that is not right are not kept: its
    /// reader will tell why.
    pub fn keep(&self, folder: &Path) {
        if self.end == Some(Ok(())) && self.contents.check().is_ok() {
            self.contents.write(folder, self.seen);
        }
    }
}

/// What the headers of a piece of an archive tell.
#[derive(Default)]
struct Piece {
    contents: Contents,
    /// Where the first header after it is; `None` where the archive ends.
    next: Option<u64>,
}

impl Piece {
    /// Goes from header to header, without reading the files, from the one at `at` to the first at `end` or after.
    fn read(parts: &mut Parts, mut at: u64, end: u64) -> Result<Self> {
        let mut piece = Self::default();
        let mut header = [0; BLOCK];
        while at < end {
            parts
                .read(at, &mut header)
                .context("the archive is cut short")?;
            let Some(next) = piece.contents.add(&header, at)? else {
                return Ok(piece);
            };
            at = next;
        }
        piece.next = Some(at);
        Ok(piece)
    }
}

/// The first block between two places that looks like a header, found by reading all that is before it, most often the rest
/// of a file. Only the headers before it tell whether it is one.
fn find_header(parts: &mut Parts, from: u64, end: u64) -> Option<u64> {
    let mut blocks = vec![[0; BLOCK]; 128];
    let mut at = from;
    while at < end {
        let count = (end - at).div_ceil(BLOCK as u64).min(128) as usize;
        let blocks = &mut blocks[..count];
        parts.read(at, blocks.as_flattened_mut()).ok()?;
        if let Some(i) = blocks.iter().position(|block| size_of(block).is_some()) {
            return Some(at + (i * BLOCK) as u64);
        }
        at += (count * BLOCK) as u64;
    }
    None
}

impl Archive {
    /// Finds the files by the index an earlier run or the download left, or else by their headers, and leaves an index.
    pub fn open(paths: Vec<PathBuf>) -> Result<Self> {
        let folder = paths[0].parent().context("an archive without a folder")?;
        let size = Parts::open(&paths)?.size();
        let contents = match Contents::kept(folder, size) {
            Some(contents) => contents,
            None => {
                let contents = Self::explore(&paths)?;
                contents.write(folder, size);
                contents
            }
        };
        Ok(Self { paths, contents })
    }

    /// Finds the files from their headers, each of which tells where the next one is. The pieces are read at once, each from
    /// what looks like a header; one that does not begin where the one before leads is read again from there. The files, and
    /// whether the archive is refused, are those of going through them all from the first.
    fn explore(paths: &[PathBuf]) -> Result<Contents> {
        let open = || -> Result<Parts> {
            let parts = Parts::open(paths)?;
            parts.expect_small_reads();
            Ok(parts)
        };
        let mut parts = open()?;
        let length = (parts.size() / PIECES).next_multiple_of(BLOCK as u64);
        // The last one goes on to the end of the archive.
        let end_of = |i: u64| {
            if i + 1 == PIECES {
                u64::MAX
            } else {
                (i + 1) * length
            }
        };
        let pieces: Vec<_> = (0..PIECES)
            .into_par_iter()
            .map(|i| -> Result<_> {
                let mut parts = open()?;
                let end = end_of(i).min(parts.size());
                let first = find_header(&mut parts, i * length, end);
                Ok(first.map(|first| (first, Piece::read(&mut parts, first, end_of(i)))))
            })
            .collect::<Result<_>>()?;
        let mut contents = Contents::default();
        let mut next = Some(0);
        for (i, piece) in (0..).zip(pieces) {
            let Some(at) = next else {
                break;
            };
            let piece = match piece {
                Some((first, piece)) if first == at => piece?,
                _ => Piece::read(&mut parts, at, end_of(i))?,
            };
            contents.traces.extend(piece.contents.traces);
            contents.heatmaps.extend(piece.contents.heatmaps);
            next = piece.next;
        }
        contents.check()?;
        Ok(contents)
    }

    /// Calls `work` on each of these files, decompressed, on `jobs` threads: each takes the next one, reads it, and adds up
    /// in its own `T`.
    pub fn read<T: Send>(
        &self,
        entries: &[Entry],
        jobs: usize,
        new: impl Fn() -> T + Sync,
        work: impl Fn(&mut T, u32, &[u8]) -> Result<()> + Sync,
    ) -> Result<Vec<T>> {
        let (next, is_refused) = (AtomicUsize::new(0), AtomicBool::new(false));
        let run = || -> Result<T> {
            let mut parts = Parts::open(&self.paths)?;
            let (mut sum, mut gzip) = (new(), Decompressor::new());
            let (mut content, mut plain) = (Vec::new(), Vec::new());
            while !is_refused.load(Ordering::Relaxed)
                && let Some(entry) = entries.get(next.fetch_add(1, Ordering::Relaxed))
            {
                content.resize(entry.size as usize, 0);
                parts
                    .read(entry.at, &mut content)
                    .context("the archive is cut short")?;
                let plain = decompressed(&mut gzip, &content, &mut plain)
                    .context("a file of the archive is damaged")?;
                work(&mut sum, entry.key, plain)?;
            }
            Ok(sum)
        };
        let run = || run().inspect_err(|_| is_refused.store(true, Ordering::Relaxed));
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..jobs).map(|_| scope.spawn(run)).collect();
            threads
                .into_iter()
                .map(|thread| {
                    thread
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        })
    }
}

/// The size a header gives, once its sum is checked.
fn size_of(header: &[u8; BLOCK]) -> Option<u64> {
    let octal = |field: &[u8]| {
        let text = std::str::from_utf8(field).ok()?;
        u64::from_str_radix(text.trim_matches([' ', '\0']), 8).ok()
    };
    // The sum is made with its own field full of spaces.
    let sum: u64 = header
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u64::from(*b)
            }
        })
        .sum();
    (octal(&header[148..156]) == Some(sum)).then(|| octal(&header[124..136]))?
}

/// Decompresses a gzip file of one member, and gives what it holds: `plain` is the room for it, kept from one to the next.
/// Anything after this member is refused, unless it ends with the very size of what the member holds: the library does not
/// tell where it stopped. A trace cut in two members would then be refused by its reader, as incomplete.
fn decompressed<'a>(
    gzip: &mut Decompressor,
    content: &[u8],
    plain: &'a mut Vec<u8>,
) -> Option<&'a [u8]> {
    // The file ends with the size of what it holds, which deflate makes 1032 times smaller at most.
    let size = u32::from_le_bytes(*content.last_chunk()?) as usize;
    if size > content.len().saturating_mul(1032) {
        return None;
    }
    if plain.len() < size {
        plain.resize(size, 0);
    }
    let plain = &mut plain[..size];
    // The sum of the content is checked too.
    (gzip.gzip_decompress(content, plain).ok()? == size).then_some(plain)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    pub fn entry(name: &str, content: &[u8]) -> Vec<u8> {
        let mut header = [0u8; BLOCK];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[124..135].copy_from_slice(format!("{:011o}", content.len()).as_bytes());
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        let mut entry = [&header[..], content].concat();
        entry.resize(entry.len().next_multiple_of(BLOCK), 0);
        entry
    }

    pub fn gzip(content: &[u8]) -> Vec<u8> {
        let mut file = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        file.write_all(content).unwrap();
        file.finish().unwrap()
    }

    #[test]
    fn the_files_of_an_archive_in_two_parts_are_read() {
        let trace = |address: &str, content: &str| {
            let name = format!("./traces/00/trace_full_{address}.json");
            entry(&name, &gzip(content.as_bytes()))
        };
        // What looks like the headers of traces in a file is not taken for them, wherever a piece begins.
        let mut decoy = [vec![7; BLOCK], trace("000001", "1").repeat(12)].concat();
        decoy.truncate(24 * BLOCK);
        let mut tar = entry("./README.txt", &decoy);
        for i in 0..100 {
            tar.extend(trace(&format!("{i:06x}"), &i.to_string()));
        }
        tar.extend(trace("~00000a", "not one of ICAO"));
        // Neither is a trace.
        tar.extend(entry("./traces/README", b"-"));
        tar.extend(entry("./other/000001.json", b"-"));
        tar.extend(entry("./heatmap/47.bin.ttf", &gzip(b"1000")));
        let end = [0; 2 * BLOCK];
        // Nor is what follows the end.
        let whole = [&tar[..], &end, &trace("000002", "2")].concat();
        let folder = std::env::temp_dir().join(format!("overflight-tar-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            std::fs::write(folder.join(name), bytes).unwrap();
            folder.join(name)
        };
        let add = |sum: &mut u32, key: u32, plain: &[u8]| {
            let read: u32 = std::str::from_utf8(plain)?.parse()?;
            assert!(read == key || (read, key) == (1000, 47));
            *sum += read;
            Ok(())
        };
        // Cut in a file passed over, in a header, in a trace.
        for cut in [10_000, 12_900, 13_400] {
            let paths = vec![write("aa", &whole[..cut]), write("ab", &whole[cut..])];
            let archive = Archive::open(paths).unwrap();
            let explored = Archive::explore(&archive.paths).unwrap();
            assert_eq!(archive.contents, explored);
            // As it is downloaded, by pieces of any size.
            for length in [1, 500, 4096, whole.len()] {
                let mut follower = Follower::default();
                whole
                    .chunks(length)
                    .for_each(|bytes| follower.follow(bytes));
                assert_eq!(follower.contents, explored);
                std::fs::remove_file(folder.join(INDEX)).unwrap();
                follower.keep(&folder);
                assert_eq!(
                    Contents::kept(&folder, whole.len() as u64),
                    Some(explored.clone())
                );
            }
            let sum = |entries: &[Entry]| -> u32 {
                archive.read(entries, 3, || 0, add).unwrap().iter().sum()
            };
            assert_eq!(sum(&archive.contents.traces), 4950);
            assert_eq!(sum(&archive.contents.traces[7..9]), 15);
            assert_eq!(sum(&archive.contents.heatmaps), 1000);
        }
        // An index of another archive, or damaged, is not believed.
        let size = whole.len() as u64;
        assert_eq!(Contents::kept(&folder, size - 1), None);
        let mut index = std::fs::read(folder.join(INDEX)).unwrap();
        index[100] ^= 1;
        write(INDEX, &index);
        assert_eq!(Contents::kept(&folder, size), None);
        // It is made again, then used.
        let open = || {
            let paths = vec![folder.join("aa"), folder.join("ab")];
            Archive::open(paths).unwrap().contents
        };
        let explored = open();
        assert_eq!(Contents::kept(&folder, size).as_ref(), Some(&explored));
        let mut fewer = explored.clone();
        fewer.traces.pop();
        fewer.write(&folder, size);
        assert_eq!(open(), fewer);
        // One without a heatmap is believed too.
        fewer.heatmaps.clear();
        fewer.write(&folder, size);
        assert_eq!(open(), fewer);
        forget_index(&folder).unwrap();
        forget_index(&folder).unwrap();
        // One that cannot be written does not stop the run.
        std::fs::create_dir(folder.join(INDEX)).unwrap();
        assert_eq!(open(), explored);
        // One that cannot be removed does.
        assert!(forget_index(&folder).is_err());
        std::fs::remove_dir(folder.join(INDEX)).unwrap();
        let refused = |bytes: &[u8]| -> String {
            _ = std::fs::remove_file(folder.join(INDEX));
            let mut follower = Follower::default();
            follower.follow(bytes);
            follower.keep(&folder);
            // An index is kept only for an archive whose headers are right.
            assert!(
                Contents::kept(&folder, bytes.len() as u64)
                    .is_none_or(|_| Archive::explore(&[write("bad", bytes)]).is_ok())
            );
            let read = Archive::open(vec![write("bad", bytes)])
                .and_then(|archive| archive.read(&archive.contents.traces, 3, || 0, add));
            format!("{:#}", read.unwrap_err())
        };
        assert!(refused(&tar).contains("cut short"));
        assert!(refused(&tar[..11_000]).contains("cut short"));
        let ended = |entry: Vec<u8>| [&entry[..], &end].concat();
        assert!(refused(&ended(trace("00000a", "x"))).contains("invalid digit"));
        assert!(refused(&ended(trace("00000a", "10").repeat(2))).contains("two traces"));
        assert!(refused(&ended(trace("0000a", "10"))).contains("names no address"));
        let mut damaged = whole.clone();
        damaged[3] ^= 1;
        assert!(refused(&damaged).contains("the archive is damaged"));
        let mut damaged = ended(trace("00000a", "10"));
        damaged[BLOCK + 12] ^= 1;
        assert!(refused(&damaged).contains("a file of the archive is damaged"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_trace_is_decompressed_whole_or_refused() {
        let content = b"a trace, a trace, a trace".repeat(100);
        let right = gzip(&content);
        let (mut reader, mut plain) = (Decompressor::new(), Vec::new());
        let mut read =
            |gzip: &[u8]| decompressed(&mut reader, gzip, &mut plain).map(<[u8]>::to_vec);
        assert_eq!(read(&right).as_deref(), Some(&content[..]));
        // The room left by a longer one is not taken for its content.
        assert_eq!(read(&gzip(b"short")).as_deref(), Some(&b"short"[..]));
        assert_eq!(read(&right[..right.len() - 1]), None);
        assert_eq!(read(b"no"), None);
        assert_eq!(read(&[right.clone(), gzip(b"more")].concat()), None);
        // The one case of two members that is not seen.
        let twins = [gzip(b"one"), gzip(b"two")].concat();
        assert_eq!(read(&twins).as_deref(), Some(&b"one"[..]));
        // Its content, its sum, then its size.
        for i in [right.len() / 2, right.len() - 5, right.len() - 1] {
            let mut wrong = right.clone();
            wrong[i] ^= 0x40;
            assert_eq!(read(&wrong), None, "{i}");
        }
    }

    #[test]
    fn a_header_is_found_among_blocks_that_are_none() {
        let path = std::env::temp_dir().join(format!("overflight-header-{}", std::process::id()));
        let trace = entry("./traces/00/trace_full_000001.json", b"1");
        let bytes = [vec![7; 200 * BLOCK], trace.clone(), trace].concat();
        std::fs::write(&path, &bytes).unwrap();
        let mut parts = Parts::open(&[path.clone(), path.clone()]).unwrap();
        assert_eq!(parts.size(), 2 * bytes.len() as u64);
        let at = |block: usize| (block * BLOCK) as u64;
        for (from, end, found) in [
            (3, at(204), Some(at(200))),
            (3, at(200) + 1, Some(at(200))),
            (3, at(200), None),
            (199, at(201), Some(at(200))),
            (201, at(204), Some(at(202))),
            (200, at(200), None),
        ] {
            assert_eq!(find_header(&mut parts, at(from), end), found, "{from}");
        }
        // A piece ends before the first header at its end, which is of the next one.
        let piece = Piece::read(&mut parts, at(200), at(202)).unwrap();
        assert_eq!(
            (piece.contents.traces.len(), piece.next),
            (1, Some(at(202)))
        );
        std::fs::remove_file(path).unwrap();
    }
}
