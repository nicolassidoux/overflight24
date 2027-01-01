//! What a map is made from: where each file is on the web, whether it is already there, and its download.

use crate::weather::LATE_DAYS;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::archive::{Follower, forget_index};
use crate::card::Card;
use crate::grid::Grid;
use crate::http;
use crate::place::{LatLon, Place};
use crate::progress::duration;
use crate::storage::Storage;
use crate::time::{Day, Hour, Period};

/// Aircraft are heard, so followed, this far outside the map.
pub const MARGIN_KM: u32 = 30;
/// Weather further than this is not that of the place.
const STATION_KM: f64 = 100.0;
/// The nearest station, and those that fill its gaps.
const STATIONS: usize = 3;
/// The stations whose files are looked for on the web at once, chosen by us: at Munich, 34 one by one took 15 s, by 8 some 3 s.
const ASKED: usize = 8;
/// The largest gap between two observations of the weather.
pub const WEATHER_GAP_H: i64 = 6;
const KM_PER_DEGREE: f64 = 110.5;

/// What follows the date in the tag of a release.
const RELEASE: &str = "-planes-readsb-prod-0";
/// GitHub lists 1 000 releases at most, some eleven months; the others are asked for one by one.
const RELEASE_PAGES: u32 = 10;
/// Up to this many days, all are asked for one by one. GitHub answers 60 questions an hour.
const FEW_DAYS: usize = 8;

/// A download, in bytes a second.
const SPEED: f64 = 10e6;
/// What a day takes, in seconds, if only the aircraft near the map are read: the disk sets it, here a SATA solid-state one.
const READING_S: f64 = 7.0;
/// What a thread takes to compute the sound of a day over a cell, in seconds, measured on 8 threads.
const SOUND_S: f64 = 0.0009;
/// The same for the fast computation, with cells of 250 m: it depends more on the area than on the cells.
const FAST_SOUND_S: f64 = 0.0002;
/// The same with a graphics card, whatever the threads, in times its trial. Measured at Munich on 1 July 2026: 0.006 with a
/// GeForce RTX 2080 Ti, 0.007 with a 940MX, 0.009 with an Intel HD Graphics 620.
const CARD_SOUND: f64 = 0.007;

/// The files of each day.
type Days = BTreeMap<Day, Vec<Download>>;

const TILES: &str = "https://copernicus-dem-30m.s3.amazonaws.com";
const GEOID: &str = "https://cdn.proj.org/us_nga_egm08_25.tif";
const GEOID_SHA256: &str = "4191d471eefebf24091b56dbc604353cb3b8cf8cc70e448bb9ae56a272bef17a";
const REGISTRY: &str =
    "https://s3.opensky-network.org/data-samples/metadata/aircraft-database-complete-2025-08.csv";
const WEATHER: &str = "https://www.ncei.noaa.gov/oa/global-historical-climatology-network/hourly";

/// A file of the web and its place on the disk. Under its own name on the disk, a file is whole.
pub struct Download {
    url: String,
    pub path: PathBuf,
    size: u64,
    sha256: Option<String>,
    present: bool,
}

pub struct Station {
    pub id: String,
    pub name: String,
    pub km: f64,
    pub files: Vec<Download>,
}

pub struct Inputs {
    /// Each day with its archive, cut in several files; the day after the period is there for the trips.
    pub days: Days,
    /// Days adsb.lol did not publish.
    pub absent: Vec<Day>,
    pub terrain: Vec<Download>,
    pub geoid: Download,
    pub registry: Download,
    /// The nearest first.
    pub stations: Vec<Station>,
}

impl Download {
    /// Finds the size of a file; `None` if the web has no such file.
    fn find(url: String, path: PathBuf) -> Result<Option<Self>> {
        let present = path.exists();
        let size = if present {
            Some(fs::metadata(&path)?.len())
        } else {
            http::size(&url)?
        };
        Ok(size.map(|size| Self {
            url,
            path,
            size,
            sha256: None,
            present,
        }))
    }

    /// The same, for a file that changes: one written before `since` is kept only if its size is still that of the web.
    fn find_since(url: String, path: PathBuf, since: SystemTime) -> Result<Option<Self>> {
        let written = fs::metadata(&path).and_then(|file| file.modified());
        if written.is_ok_and(|written| written >= since) {
            return Self::find(url, path);
        }
        let size = http::size(&url)?;
        Ok(size.map(|size| Self {
            present: fs::metadata(&path).is_ok_and(|file| file.len() == size),
            url,
            path,
            size,
            sha256: None,
        }))
    }

    /// A file already there, for the tests.
    #[cfg(test)]
    pub fn kept(path: PathBuf) -> Self {
        Self {
            url: String::new(),
            path,
            size: 0,
            sha256: None,
            present: true,
        }
    }

    fn required(url: String, path: PathBuf) -> Result<Self> {
        let missing = format!("{url}: no such file");
        Self::find(url, path)?.context(missing)
    }

    fn fetch(&self, follower: Option<&mut Follower>) -> Result<()> {
        if self.present {
            return Ok(());
        }
        http::download(
            &self.url,
            &self.path,
            self.size,
            self.sha256.as_deref(),
            follower,
        )
    }
}

pub fn find(place: &Place, grid: &Grid, period: Period, storage: &Storage) -> Result<Inputs> {
    // The cells of the edge hold samples beyond their centre.
    let reach_km = (grid.radius + grid.side) / 1000.0;
    let (days, absent) = days(period, storage)?;
    let geoid = Download::required(GEOID.to_owned(), storage.path("geoid/us_nga_egm08_25.tif"))?;
    Ok(Inputs {
        days,
        absent,
        terrain: terrain(place.at, reach_km, storage)?,
        geoid: Download {
            sha256: Some(GEOID_SHA256.to_owned()),
            ..geoid
        },
        registry: Download::required(
            REGISTRY.to_owned(),
            storage.path("registry").join(file_name(REGISTRY)),
        )?,
        stations: stations(place.at, period, storage)?,
    })
}

fn file_name(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

// Days of adsb.lol

fn days(period: Period, storage: &Storage) -> Result<(Days, Vec<Day>)> {
    let mut found = BTreeMap::new();
    let mut wanted: BTreeMap<i16, BTreeSet<Day>> = BTreeMap::new();
    let (after, today) = (period.last.day().next(), Day::today());
    if period.last.day() >= today {
        bail!("the last day possible is the day before today, which is {today} in UTC");
    }
    for day in period.days().chain([after]).filter(|day| *day < today) {
        match kept_day(day, storage)? {
            Some(files) => drop(found.insert(day, files)),
            None => drop(wanted.entry(day.date().year()).or_default().insert(day)),
        }
    }
    for (year, wanted) in &mut wanted {
        let releases =
            format!("https://api.github.com/repos/adsblol/globe_history_{year}/releases");
        if wanted.len() > FEW_DAYS {
            for page in 1..=RELEASE_PAGES {
                let url = format!("{releases}?per_page=100&page={page}");
                let page: Vec<Value> = serde_json::from_str(&http::text(&url)?).context(url)?;
                for release in &page {
                    if let Some(day) = release_day(release).filter(|day| wanted.contains(day)) {
                        found.insert(day, release_files(release, day, storage)?);
                        wanted.remove(&day);
                    }
                }
                if wanted.is_empty() || page.is_empty() {
                    break;
                }
            }
        }
        for day in wanted.clone() {
            let tag = format!("v{}{RELEASE}", day.to_string().replace('-', "."));
            if let Some(text) = http::text_if_any(&format!("{releases}/tags/{tag}"))? {
                let release = serde_json::from_str(&text).context(tag)?;
                found.insert(day, release_files(&release, day, storage)?);
                wanted.remove(&day);
            }
        }
    }
    let absent: Vec<Day> = wanted
        .into_values()
        .flatten()
        .filter(|day| *day != after)
        .collect();
    if absent.len() == period.days().count() {
        bail!("adsb.lol has published no day of this period");
    }
    Ok((found, absent))
}

/// The files of a day already there, listed by the `SHA256SUMS` written after them.
fn kept_day(day: Day, storage: &Storage) -> Result<Option<Vec<Download>>> {
    let folder = storage.day(day);
    let Ok(sums) = fs::read_to_string(folder.join("SHA256SUMS")) else {
        return Ok(None);
    };
    let mut files = Vec::new();
    for line in sums.lines() {
        let (sha256, name) = line
            .split_once("  ")
            .with_context(|| format!("{day}: SHA256SUMS is not readable"))?;
        let path = folder.join(name);
        let Ok(metadata) = fs::metadata(&path) else {
            return Ok(None);
        };
        files.push(Download {
            url: String::new(),
            path,
            size: metadata.len(),
            sha256: Some(sha256.to_owned()),
            present: true,
        });
    }
    Ok((!files.is_empty()).then_some(files))
}

fn release_day(release: &Value) -> Option<Day> {
    let day = release["tag_name"]
        .as_str()?
        .strip_prefix('v')?
        .strip_suffix(RELEASE)?;
    Day::parse(&day.replace('.', "-"))
}

fn release_files(release: &Value, day: Day, storage: &Storage) -> Result<Vec<Download>> {
    let read = |asset: &Value| {
        let name = asset["name"].as_str()?;
        let path = storage.day(day).join(name);
        if name.contains(['/', '\\']) {
            return None;
        }
        let size = asset["size"].as_u64()?;
        Some(Download {
            url: asset["browser_download_url"].as_str()?.to_owned(),
            present: fs::metadata(&path).is_ok_and(|m| m.len() == size),
            path,
            size,
            // GitHub gives none for the files put there before the middle of 2025.
            sha256: asset["digest"]
                .as_str()
                .and_then(|digest| Some(digest.strip_prefix("sha256:")?.to_owned())),
        })
    };
    let files: Option<Vec<Download>> = release["assets"]
        .as_array()
        .and_then(|assets| assets.iter().map(read).collect());
    let mut files = files
        .filter(|f| !f.is_empty())
        .with_context(|| format!("adsb.lol: the release of {day} is not readable"))?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

// Terrain

/// The tiles a disc touches, each named by its south-west corner.
fn tiles_around(at: LatLon, km: f64) -> Vec<(i32, i32)> {
    let north_south = km / KM_PER_DEGREE;
    let farthest = (at.lat.abs() + north_south).min(89.0);
    let east_west = north_south / farthest.to_radians().cos();
    let (south, north) = (
        (at.lat - north_south).floor() as i32,
        (at.lat + north_south).floor() as i32,
    );
    let (west, east) = (
        (at.lon - east_west).floor() as i32,
        (at.lon + east_west).floor() as i32,
    );
    (south..=north)
        .flat_map(|lat| (west..=east).map(move |lon| (lat, (lon + 180).rem_euclid(360) - 180)))
        .collect()
}

fn tile_name((lat, lon): (i32, i32)) -> String {
    let (ns, ew) = (
        if lat < 0 { 'S' } else { 'N' },
        if lon < 0 { 'W' } else { 'E' },
    );
    format!(
        "Copernicus_DSM_COG_10_{ns}{:02}_00_{ew}{:03}_00_DEM",
        lat.abs(),
        lon.abs()
    )
}

/// Copernicus does not publish the tiles of Armenia and Azerbaijan. Elsewhere a tile that is not listed is the sea.
fn is_withheld((lat, lon): (i32, i32)) -> bool {
    (38..=41).contains(&lat) && (43..=50).contains(&lon)
}

fn terrain(at: LatLon, km: f64, storage: &Storage) -> Result<Vec<Download>> {
    let list = storage.index("tiles.txt", &format!("{TILES}/tileList.txt"))?;
    let listed: BTreeSet<&str> = list.lines().map(str::trim).collect();
    let mut tiles = Vec::new();
    for tile in tiles_around(at, km) {
        let name = tile_name(tile);
        if listed.contains(name.as_str()) {
            let path = storage.path("terrain").join(format!("{name}.tif"));
            tiles.push(Download::required(
                format!("{TILES}/{name}/{name}.tif"),
                path,
            )?);
        } else if is_withheld(tile) {
            bail!(
                "the terrain is not known here: Copernicus does not publish that of Armenia, Azerbaijan and their borders"
            );
        }
    }
    Ok(tiles)
}

// Weather

fn stations(at: LatLon, period: Period, storage: &Storage) -> Result<Vec<Station>> {
    let list = storage.index(
        "stations.txt",
        &format!("{WEATHER}/doc/ghcnh-station-list.txt"),
    )?;
    let mut near: Vec<(f64, &str, &str)> = list
        .lines()
        .filter_map(|line| {
            let (id, lat, lon) = (line.get(..11)?, line.get(11..20)?, line.get(20..30)?);
            let km = at.distance_km(LatLon {
                lat: lat.trim().parse().ok()?,
                lon: lon.trim().parse().ok()?,
            });
            (km <= STATION_KM).then(|| (km, id, line.get(38..68).unwrap_or("").trim()))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
    let year = |hour: i64| Hour(hour).day().date().year();
    let years = year(period.first.0 - WEATHER_GAP_H)..=year(period.last.0 + WEATHER_GAP_H);
    let of_period = year(period.first.0)..=year(period.last.0);
    // The file of a year grows with it: one written before the weather of the period was all there may be too short.
    let settled = Duration::from_secs(((period.last.day().0 + LATE_DAYS) * 86_400) as u64);
    let settled = SystemTime::UNIX_EPOCH + settled;
    // The files of a station, if it has those of the period.
    let files_of = |id: &str| -> Result<Option<Vec<Download>>> {
        let mut files = Vec::new();
        for year in years.clone() {
            let file = format!("GHCNh_{id}_{year}.psv");
            let url = format!("{WEATHER}/access/by-year/{year}/psv/{file}");
            let found = Download::find_since(url, storage.path("weather").join(file), settled)?;
            if found.is_none() && of_period.contains(&year) {
                return Ok(None);
            }
            files.extend(found);
        }
        Ok(Some(files))
    };
    let mut stations = Vec::new();
    'nearest: for near in near.chunks(ASKED) {
        let answers: Vec<_> = std::thread::scope(|scope| {
            let files_of = &files_of;
            let asked: Vec<_> = near
                .iter()
                .map(|(_, id, _)| scope.spawn(move || files_of(id)))
                .collect();
            asked
                .into_iter()
                .map(|one| one.join().expect("it does not panic"))
                .collect()
        });
        // From the nearest: neither a file nor a failure of one further than those needed counts.
        for ((km, id, name), files) in near.iter().zip(answers) {
            if let Some(files) = files? {
                stations.push(Station {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    km: *km,
                    files,
                });
                if stations.len() == STATIONS {
                    break 'nearest;
                }
            }
        }
    }
    if stations.is_empty() {
        bail!("no weather station within {STATION_KM} km has data for this period");
    }
    Ok(stations)
}

// Announce and download

impl Inputs {
    fn fixed(&self) -> impl Iterator<Item = &Download> {
        self.terrain
            .iter()
            .chain([&self.geoid, &self.registry])
            .chain(self.stations.iter().flat_map(|s| &s.files))
    }

    /// Tells what is to be downloaded, the time it all takes, and what may surprise. The day after the period is read, but its
    /// sound is not computed.
    pub fn announce(
        &self,
        storage: &Storage,
        grid: &Grid,
        jobs: usize,
        days_of_sound: usize,
        is_fast: bool,
        card: Option<&Card>,
    ) {
        println!(
            "\n  {:<34}{:>6}{:>12}{:>14}",
            "", "files", "total", "to download"
        );
        let mut left = 0;
        let mut line = |what: &str, files: &[&Download]| {
            let total: u64 = files.iter().map(|f| f.size).sum();
            let missing: u64 = files.iter().filter(|f| !f.present).map(|f| f.size).sum();
            left += missing;
            println!(
                "  {what:<34}{:>6}{:>9.2} GB{:>11.2} GB",
                files.len(),
                total as f64 / 1e9,
                missing as f64 / 1e9
            );
        };
        line(
            &format!("Positions, {} days", self.days.len()),
            &self.days.values().flatten().collect::<Vec<_>>(),
        );
        line("Terrain", &self.terrain.iter().collect::<Vec<_>>());
        line("Geoid", &[&self.geoid]);
        line("Aircraft", &[&self.registry]);
        line(
            "Weather",
            &self
                .stations
                .iter()
                .flat_map(|s| &s.files)
                .collect::<Vec<_>>(),
        );
        println!(
            "  {:.2} GB to download, kept in {}",
            left as f64 / 1e9,
            storage.folder().display()
        );
        let days = self.days.len() as f64;
        let sound_s = match (card, is_fast) {
            (Some(card), _) => CARD_SOUND * card.trial.as_secs_f64(),
            (_, true) => FAST_SOUND_S / jobs as f64,
            _ => SOUND_S / jobs as f64,
        };
        let reading = days * READING_S;
        let sound = days_of_sound as f64 * grid.len() as f64 * sound_s;
        let downloading = left as f64 / SPEED;
        println!(
            "  Some {}: downloading {} at 10 MB/s, reading {}, computing {} for a traffic such as that of Munich",
            duration(downloading + reading + sound),
            duration(downloading),
            duration(reading),
            duration(sound)
        );
        for station in &self.stations {
            println!(
                "  Weather station: {} ({}), at {:.0} km",
                station.name, station.id, station.km
            );
        }
        for day in &self.absent {
            println!("  WARNING: adsb.lol has not published {day}: left out of the map");
        }
    }

    /// The day after the period, if adsb.lol has not published it: the trips under way at the end are then cut short.
    pub fn lacks_after(&self, period: Period) -> Option<Day> {
        let after = period.last.day().next();
        (!self.days.contains_key(&after)).then_some(after)
    }

    /// The room the downloads need, in bytes.
    pub fn disk_needed(&self) -> u64 {
        let missing = |file: &Download| if file.present { 0 } else { file.size };
        let days = self.days.values().flatten();
        self.fixed().chain(days).map(missing).sum()
    }

    /// Everything but the days.
    pub fn download(&self) -> Result<()> {
        self.fixed().try_for_each(|file| file.fetch(None))
    }

    pub fn download_days(&self) -> Result<()> {
        self.days.values().try_for_each(|files| download_day(files))
    }
}

fn download_day(files: &[Download]) -> Result<()> {
    if files.iter().all(|file| file.present && file.url.is_empty()) {
        return Ok(());
    }
    let folder = files[0].path.parent().context("a file without a folder")?;
    forget_index(folder)?;
    // A part already there does not go by: the first run that reads the archive makes the index.
    let mut follower = (!files.iter().any(|file| file.present)).then(Follower::default);
    files
        .iter()
        .try_for_each(|file| file.fetch(follower.as_mut()))?;
    if let Some(follower) = follower {
        follower.keep(folder);
    }
    let sums: String = files
        .iter()
        .map(|f| {
            format!(
                "{}  {}\n",
                f.sha256.as_deref().unwrap_or(""),
                file_name(&f.url)
            )
        })
        .collect();
    let path = folder.join("SHA256SUMS");
    // Under its own name, it says that the day is whole.
    let part = path.with_extension("part");
    fs::write(&part, sums)
        .and_then(|()| fs::rename(&part, &path))
        .with_context(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_whose_archive_changes_loses_its_index() {
        let folder = std::env::temp_dir().join(format!("overflight-day-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let index = folder.join("index.gz");
        fs::write(&index, "of the archive before").unwrap();
        let mut part = Download::kept(folder.join("day.tar.aa"));
        download_day(std::slice::from_ref(&part)).unwrap();
        assert!(index.exists());
        part.url = "https://example.org/day.tar.aa".to_owned();
        download_day(&[part]).unwrap();
        assert!(!index.exists());
        let sums = fs::read_to_string(folder.join("SHA256SUMS")).unwrap();
        assert_eq!(sums, "  day.tar.aa\n");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_tiles_around_a_place_are_named_by_their_south_west_corner() {
        let munich = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        assert_eq!(tiles_around(munich, 10.0), [(48, 11)]);
        assert_eq!(tiles_around(munich, 130.0).len(), 3 * 5);
        assert_eq!(
            tile_name((-1, -5)),
            "Copernicus_DSM_COG_10_S01_00_W005_00_DEM"
        );
        assert_eq!(
            tiles_around(
                LatLon {
                    lat: 0.5,
                    lon: 179.9
                },
                20.0
            ),
            [(0, 179), (0, -180)]
        );
    }

    #[test]
    fn a_release_gives_its_day_and_its_files() {
        let storage = Storage::open(&std::env::temp_dir()).unwrap();
        let asset = |name: &str| serde_json::json!({ "name": name, "size": 7, "digest": "sha256:ab", "browser_download_url": format!("https://x/{name}") });
        let release = |tag: &str, assets: Vec<Value>| serde_json::json!({ "tag_name": tag, "assets": assets });
        let day = Day::parse("2026-07-08").unwrap();
        let good = release(
            "v2026.07.08-planes-readsb-prod-0",
            vec![asset("d.tar.ab"), asset("d.tar.aa")],
        );
        assert_eq!(release_day(&good), Some(day));
        assert_eq!(
            release_day(&release("v2026.07.08-planes-readsb-staging-0", vec![])),
            None
        );
        let files = release_files(&good, day, &storage).unwrap();
        assert!(
            files[0].path.ends_with("adsb.lol/2026-07-08/d.tar.aa")
                && files[0].size == 7
                && !files[0].present
        );
        assert!(release_files(&release("", vec![]), day, &storage).is_err());
        assert!(release_files(&release("", vec![asset("../x")]), day, &storage).is_err());
    }

    /// An empty folder for a test.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("overflight-{name}-{}", std::process::id()));
        _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Writes a file with the folders it is in.
    fn write(storage: &Storage, name: &str, text: &str) -> PathBuf {
        let path = storage.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// A file of the disk, as `curl` reads it.
    fn url_of(path: &std::path::Path) -> String {
        let path = path.display().to_string().replace('\\', "/");
        format!("file:///{}", path.trim_start_matches('/'))
    }

    fn missing(url: String, path: PathBuf, size: u64) -> Download {
        Download {
            url,
            path,
            size,
            sha256: None,
            present: false,
        }
    }

    fn period(from: &str, to: &str) -> Period {
        Period {
            first: Hour::first(from).unwrap(),
            last: Hour::last(to).unwrap(),
        }
    }

    /// A line of the list of the stations.
    fn station(id: &str, lat: f64, name: &str) -> String {
        format!("{id:<11}{lat:>9.4}{:>10.4}{:8}{name:<30}\n", 11.5, "")
    }

    #[test]
    fn all_the_files_already_there_are_found_without_the_web() {
        let folder = folder("found");
        let storage = Storage::open(&folder).unwrap();
        // 12.25 km north of the edge of a tile: the disc of 12 km does not reach it, but its last cells do.
        let at = LatLon {
            lat: 48.0 + 12.25 / KM_PER_DEGREE,
            lon: 11.5,
        };
        let tiles = [(47, 11), (48, 11)].map(tile_name);
        // One that the disc does not touch.
        let further = tile_name((46, 11));
        let listed = [&tiles[0], &tiles[1], &further].map(String::as_str);
        write(&storage, "index/tiles.txt", &listed.join("\n"));
        for tile in listed {
            write(&storage, &format!("terrain/{tile}.tif"), "tile");
        }
        write(&storage, "geoid/us_nga_egm08_25.tif", "geoid");
        let registry = "aircraft-database-complete-2025-08.csv";
        write(&storage, &format!("registry/{registry}"), "registry");
        for day in ["2020-01-01", "2020-01-02"] {
            write(&storage, &format!("adsb.lol/{day}/a"), "archive");
            write(&storage, &format!("adsb.lol/{day}/SHA256SUMS"), "12ab  a\n");
        }
        // The nearest three, but not the one over 100 km away.
        let stations = [
            station("AAA00000001", at.lat + 0.5, "Middle"),
            "short\n".to_owned(),
            station("AAA00000002", at.lat - 0.1, "Near"),
            station("AAA00000003", at.lat + 0.95, "Beyond"),
            station("AAA00000004", at.lat - 0.89, "Far"),
            station("AAA00000005", at.lat + 0.85, "Fourth"),
        ];
        write(&storage, "index/stations.txt", &stations.concat());
        for i in 1..=5 {
            for year in 2019..=2021 {
                let name = format!("weather/GHCNh_AAA0000000{i}_{year}.psv");
                write(&storage, &name, "weather");
            }
        }
        let place = Place {
            id: String::new(),
            name: String::new(),
            at,
        };
        let grid = Grid::new(at, 12, 500);
        let found = find(&place, &grid, period("2020-01-01", "2020-01-01"), &storage).unwrap();
        assert_eq!(found.days.len(), 2);
        assert!(found.absent.is_empty());
        for files in found.days.values() {
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].sha256.as_deref(), Some("12ab"));
        }
        let names: Vec<_> = found
            .terrain
            .iter()
            .map(|tile| tile.path.file_stem().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, tiles);
        assert_eq!(found.geoid.sha256.as_deref(), Some(GEOID_SHA256));
        assert!(found.registry.path.ends_with(registry));
        let told = |stations: &[Station]| -> Vec<(String, usize)> {
            let one = |station: &Station| (station.name.clone(), station.files.len());
            stations.iter().map(one).collect()
        };
        let nearest = ["Near", "Middle", "Fourth"];
        // The day begins a year: the weather of its first hours is also in the file of the year before.
        assert_eq!(
            told(&found.stations),
            nearest.map(|name| (name.to_owned(), 2))
        );
        assert!((found.stations[0].km - 11.1).abs() < 0.1);
        assert_eq!(found.stations[0].id, "AAA00000002");
        for (from, to, years) in [
            ("2020-12-31", "2020-12-31", 2),
            ("2020-07-01", "2020-07-01", 1),
        ] {
            let stations = super::stations(at, period(from, to), &storage).unwrap();
            assert_eq!(
                told(&stations),
                nearest.map(|name| (name.to_owned(), years))
            );
        }
        assert_eq!(found.disk_needed(), 0);
        found.download().unwrap();
        found.download_days().unwrap();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_day_is_there_only_with_its_list_and_all_its_files() {
        let folder = folder("kept");
        let storage = Storage::open(&folder).unwrap();
        let day = Day::parse("2020-07-01").unwrap();
        let kept = || kept_day(day, &storage).unwrap().map(|files| files.len());
        assert_eq!(kept(), None);
        write(&storage, "adsb.lol/2020-07-01/SHA256SUMS", "");
        assert_eq!(kept(), None);
        write(&storage, "adsb.lol/2020-07-01/SHA256SUMS", "12  a\n34  b\n");
        write(&storage, "adsb.lol/2020-07-01/a", "a");
        assert_eq!(kept(), None);
        write(&storage, "adsb.lol/2020-07-01/b", "b");
        assert_eq!(kept(), Some(2));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_day_of_today_is_refused() {
        let folder = folder("today");
        let storage = Storage::open(&folder).unwrap();
        let today = Day::today();
        let period = Period {
            first: Hour(today.0 * 24),
            last: Hour(today.0 * 24 + 5),
        };
        let refused = days(period, &storage).err().unwrap().to_string();
        assert!(refused.contains("the day before today"), "{refused}");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_day_after_the_period_is_left_out_while_it_goes_on() {
        let folder = folder("after");
        let storage = Storage::open(&folder).unwrap();
        let today = Day::today();
        let yesterday = Day(today.0 - 1);
        for day in [yesterday, today] {
            write(&storage, &format!("adsb.lol/{day}/a"), "archive");
            write(&storage, &format!("adsb.lol/{day}/SHA256SUMS"), "12  a\n");
        }
        let period = Period {
            first: Hour(yesterday.0 * 24),
            last: Hour(yesterday.0 * 24 + 23),
        };
        let (found, absent) = days(period, &storage).unwrap();
        assert!(found.into_keys().eq([yesterday]) && absent.is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_changes_is_kept_while_its_size_is_that_of_the_web() {
        let folder = folder("since");
        let storage = Storage::open(&folder).unwrap();
        let web = url_of(&write(&storage, "web", "seven!!"));
        let path = write(&storage, "kept", "seven??");
        let now = SystemTime::now();
        let (before, after) = (
            now - Duration::from_secs(3600),
            now + Duration::from_secs(3600),
        );
        let found = |since| {
            let found = Download::find_since(web.clone(), path.clone(), since);
            let found = found.unwrap().unwrap();
            (found.present, found.size)
        };
        assert_eq!([found(before), found(after)], [(true, 7), (true, 7)]);
        fs::write(&path, "five!").unwrap();
        // One written since is believed.
        assert_eq!([found(before), found(after)], [(true, 5), (false, 7)]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_lacks_is_counted_then_downloaded() {
        let folder = folder("lacking");
        let storage = Storage::open(&folder).unwrap();
        let lacking = |name: &str, text: &str| {
            let web = write(&storage, &format!("web/{name}"), text);
            missing(url_of(&web), storage.path(name), text.len() as u64)
        };
        let day = Day::parse("2020-07-01").unwrap();
        let inputs = Inputs {
            days: BTreeMap::from([(day, vec![lacking("day/a", "12345")])]),
            absent: Vec::new(),
            terrain: vec![lacking("tile", "1234567")],
            geoid: lacking("geoid", "12345678901"),
            registry: Download {
                size: 1_000,
                ..Download::kept(PathBuf::new())
            },
            stations: vec![Station {
                id: String::new(),
                name: String::new(),
                km: 1.0,
                files: vec![lacking("weather", "12345678901234567")],
            }],
        };
        assert_eq!(inputs.disk_needed(), 5 + 7 + 11 + 17);
        inputs.download().unwrap();
        for (name, size) in [("tile", 7), ("geoid", 11), ("weather", 17)] {
            assert_eq!(fs::metadata(storage.path(name)).unwrap().len(), size);
        }
        assert!(!storage.path("day/a").exists());
        inputs.download_days().unwrap();
        let read = |name: &str| fs::read_to_string(storage.path(name)).unwrap();
        assert_eq!(
            (read("day/a"), read("day/SHA256SUMS")),
            ("12345".to_owned(), "  a\n".to_owned())
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_of_a_release_is_there_if_its_size_is_right() {
        let folder = folder("release");
        let storage = Storage::open(&folder).unwrap();
        let day = Day::parse("2026-07-08").unwrap();
        let release = serde_json::json!({ "assets": [
            { "name": "a", "size": 7, "browser_download_url": "https://x/a" },
        ]});
        for (text, is_there) in [("seven!!", true), ("six!!!", false)] {
            write(&storage, "adsb.lol/2026-07-08/a", text);
            let files = release_files(&release, day, &storage).unwrap();
            assert_eq!(files[0].present, is_there);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_terrain_is_refused_where_it_is_withheld_and_is_the_sea_elsewhere() {
        let folder = folder("terrain");
        let storage = Storage::open(&folder).unwrap();
        write(&storage, "index/tiles.txt", "none");
        for (lat, lon, is_known) in [
            (40.5, 44.5, false),
            (37.5, 44.5, true),
            (42.5, 44.5, true),
            (40.5, 42.5, true),
            (40.5, 51.5, true),
        ] {
            let found = terrain(LatLon { lat, lon }, 5.0, &storage);
            assert_eq!(found.is_ok(), is_known, "{lat} {lon}");
        }
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(
            tile_name((0, 0)),
            "Copernicus_DSM_COG_10_N00_00_E000_00_DEM"
        );
        // The parallels are shorter on the side of the pole.
        let north = LatLon {
            lat: 60.0,
            lon: 10.3,
        };
        let columns: BTreeSet<i32> = tiles_around(north, 200.0)
            .iter()
            .map(|(_, lon)| *lon)
            .collect();
        assert!(columns.into_iter().eq(6..=14));
    }
}
