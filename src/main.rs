//! Aircraft noise map around a place, computed from observed ADS-B tracks. The method is in `docs/METHOD.md`.

mod air;
mod anp;
mod archive;
mod browser;
mod card;
mod cli;
mod compute;
mod exposure;
mod grid;
mod heatmap;
mod http;
mod inputs;
mod maps;
mod math;
mod movements;
mod noise;
mod observations;
mod page;
mod path;
mod place;
mod points;
mod progress;
mod reception;
mod source;
mod storage;
mod summary;
mod terrain;
mod time;
mod trace;
mod tracks;
mod trips;
mod types;
mod weather;
mod zone;

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Context, Error, Result, bail};
use clap::Parser;

use card::{Card, Need};
use cli::{AnpData, Args};
use compute::Fixed;
use grid::Grid;
use inputs::Inputs;
use place::Place;
use progress::Progress;
use storage::Storage;
use summary::Summary;
use terrain::Terrain;
use time::{Day, Period};
use zone::Zone;

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<()> {
    let period = args.period()?;
    args.check_fast()?;
    // The computation may last hours: whether its result can be written is known before.
    let trial = args
        .output
        .join(format!("overflight-{}.part", std::process::id()));
    std::fs::write(&trial, "")
        .and_then(|()| std::fs::remove_file(&trial))
        .with_context(|| format!("the output folder {}", args.output.display()))?;
    let jobs = args
        .jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build_global()?;
    let storage = Storage::open(&args.storage)?;
    println!("Preparing: airports, weather stations, terrain tiles, days of adsb.lol");
    let aircraft = anp::aircraft();
    let substitutions = types::Substitutions::read(&aircraft);
    let place = place::find(&args.place, &storage)?;
    let zone = Zone::of(place.at, period)?;
    args.check_cells()?;
    let grid = Grid::new(place.at, args.radius, args.resolution);
    let listeners = match &args.points {
        Some(path) => points::read(path, &grid)?,
        None => Vec::new(),
    };
    let inputs = inputs::find(&place, &grid, period, &storage)?;
    println!("\n{}, {:.4} {:.4}", place.name, place.at.lat, place.at.lon);
    println!(
        "  radius {} km, cells of {} m, {period}",
        args.radius, args.resolution
    );
    let (card, lack) = card(args, &exposure::need(&grid))?;
    let tables = args.anp_data.tables();
    inputs.announce(
        &storage,
        &grid,
        jobs,
        tables.len() * (period.days().count() - inputs.absent.len()),
        args.fast,
        card.as_ref(),
    );
    if let Some(day) = inputs.lacks_after(period) {
        println!(
            "  WARNING: adsb.lol has not published {day}: the long flights that leave in the last hours are computed too light"
        );
    }
    storage.check_free_space(inputs.disk_needed())?;
    if let Some(lack) = lack {
        println!(
            "\n  WARNING: {lack:#}. The processor will compute the sound, which may take very long"
        );
    }
    let stdin = std::io::stdin();
    confirm(args.yes, stdin.is_terminal(), &mut stdin.lock())?;

    let progress = Progress::begin("\nDownloading all but the positions");
    inputs.download()?;
    progress.end();
    let progress = Progress::begin("Reading the terrain, the weather and the register");
    let terrain = Terrain::read(&inputs, &grid)?;
    let weather = weather::read(&inputs.stations, period)?;
    weather.check_end(period, Day::today())?;
    progress.end();
    let progress = Progress::begin("Downloading the positions");
    inputs.download_days()?;
    progress.end();
    let progress = Progress::begin("Reading the positions");
    let mut seen = observations::read(&inputs, &storage, &grid, place.at, period, jobs)?;
    let of_traces = std::mem::take(&mut seen.types);
    let sent = |address, callsign| seen.sent(address, callsign);
    let registry = types::Registry::read(&inputs.registry.path, of_traces, sent)?;
    progress.end();

    let fast = if args.fast { ", fast computation" } else { "" };
    let title = format!("Aircraft noise around {}{fast}", place.name);
    let mut summary = Summary::new(title.clone());
    summary.add(
        "What was computed",
        ["What", "Value"],
        description(args, &place, &inputs, &zone, &weather, period),
    );
    let fixed = Fixed {
        grid: &grid,
        terrain: &terrain,
        period,
        zone: &zone,
        aircraft: &aircraft,
        substitutions: &substitutions,
        tables,
        listeners: &listeners,
        is_fast: args.fast,
        card: card.as_ref(),
    };
    let computed = compute::maps(&fixed, seen, &registry, weather, &mut summary)?;

    let progress = Progress::begin("Writing the page");
    summary.add_reception(&grid, &computed.reception);
    summary.add_figures(&grid, tables, &computed.maps);
    summary.add_limits_and_credits(tables, args.fast);
    let page = page::write(
        &title,
        &period.to_string(),
        &grid,
        tables,
        &computed,
        &summary,
        args.fast,
    );
    let name = format!(
        "{}-{}-{}-{}km-{}m{}{}",
        place.id,
        period.first,
        period.last,
        args.radius,
        args.resolution,
        match args.anp_data {
            AnpData::Official => "",
            AnpData::Calibrated => "-calibrated",
            AnpData::Both => "-both",
        },
        if args.fast { "-fast" } else { "" }
    );
    let mut files = vec![(".html", page)];
    if args.points.is_some() {
        files.push(("-passes.csv", points::table(&listeners, computed.told)?));
    }
    for (end, text) in files {
        let path = args.output.join(format!("{name}{end}"));
        std::fs::write(&path, text).with_context(|| path.display().to_string())?;
        println!("  {}", path.display());
    }
    progress.end();
    if !args.no_browser {
        // The page is written: the run has succeeded even if no browser shows it.
        let page = args.output.join(format!("{name}.html"));
        if let Err(error) = browser::open(&page) {
            println!("\n  WARNING: the page could not be opened in the browser: {error}");
        }
    }
    Ok(())
}

/// The graphics card that will compute the sound, if there is one that can, or why there is none, unless the processor was
/// asked for. The result is the same. Fails only where the card asked for cannot.
fn card(args: &Args, need: &Need) -> Result<(Option<Card>, Option<Error>)> {
    if args.cpu {
        return Ok((None, None));
    }
    match Card::open(args.gpu, need) {
        Ok(card) => {
            println!("  sound computed by the graphics card, {}", card.name);
            Ok((Some(card), None))
        }
        Err(error) if args.gpu.is_some() => Err(error),
        Err(error) => Ok((None, Some(error))),
    }
}

/// The first table of the summary.
fn description(
    args: &Args,
    place: &Place,
    inputs: &Inputs,
    zone: &Zone,
    weather: &weather::Hours,
    period: Period,
) -> Vec<[String; 2]> {
    let mut rows = vec![
        [
            "Centre".to_owned(),
            format!("{}, {:.4} {:.4}", place.name, place.at.lat, place.at.lon),
        ],
        ["Radius".to_owned(), format!("{} km", args.radius)],
        [
            "Side of a cell".to_owned(),
            format!("{} m", args.resolution),
        ],
        ["Period".to_owned(), period.to_string()],
        [
            "Lden".to_owned(),
            format!(
                "5 dB more from 19:00 to 23:00, 10 dB more from 23:00 to 07:00, local time of {}",
                zone.name
            ),
        ],
        [
            "Lnight".to_owned(),
            "Mean over the hours from 23:00 to 07:00".to_owned(),
        ],
        ["LAeq".to_owned(), "Mean over all the hours".to_owned()],
    ];
    for (i, station) in inputs.stations.iter().enumerate() {
        let borrowed = weather.borrowed.get(&station.id);
        if i > 0 && borrowed.is_none() {
            continue;
        }
        rows.push([
            "Weather station".to_owned(),
            format!("{}, at {:.0} km", station.name, station.km)
                + &borrowed.map_or(String::new(), |hours| {
                    format!(", for {hours} hours the nearest lacks")
                }),
        ]);
    }
    for day in &inputs.absent {
        rows.push([
            "Day without positions".to_owned(),
            format!("{day}, not published by adsb.lol"),
        ]);
    }
    if let Some(day) = inputs.lacks_after(period) {
        rows.push([
            "Trips cut short".to_owned(),
            format!(
                "{day} is not published by adsb.lol: the long flights that leave in the last hours are computed too light"
            ),
        ]);
    }
    rows.push([
        "Program".to_owned(),
        format!("overflight {}", env!("CARGO_PKG_VERSION")),
    ]);
    rows
}

/// Asks whether to go on, unless the answer was given before; fails if it is not yes.
fn confirm(is_given: bool, is_terminal: bool, answers: &mut impl BufRead) -> Result<()> {
    if is_given {
        return Ok(());
    }
    if !is_terminal {
        bail!("a confirmation is needed, and there is no terminal to ask it: use --yes");
    }
    print!("\nGo on? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    answers.read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        bail!("not confirmed, only lists were downloaded");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::inputs::{Download, Station};
    use crate::place::LatLon;

    fn args(more: &str) -> Args {
        let given = "overflight MUC --from 2026-07-01 --to 2026-07-02 ".to_owned() + more;
        Args::try_parse_from(given.split_whitespace()).unwrap()
    }

    #[test]
    fn a_run_that_cannot_begin_fails() {
        // `--fast` without `--cpu`, refused before anything is read or downloaded.
        assert!(run(&args("--fast")).is_err());
    }

    #[test]
    fn a_run_goes_on_only_if_it_is_confirmed() {
        let confirm = |is_given, is_terminal, answer: &str| {
            confirm(is_given, is_terminal, &mut answer.as_bytes())
                .map_err(|error| error.to_string())
        };
        for answer in ["y\n", "Y\r\n", "yes\n"] {
            assert_eq!(confirm(false, true, answer), Ok(()));
        }
        for answer in ["n\n", "\n", "", "yesterday\n"] {
            let refused = confirm(false, true, answer).unwrap_err();
            assert!(refused.starts_with("not confirmed"), "{refused}");
        }
        // Without a terminal, what comes is not an answer.
        let refused = confirm(false, false, "y\n").unwrap_err();
        assert!(refused.ends_with("use --yes"), "{refused}");
        assert_eq!(confirm(true, false, ""), Ok(()));
    }

    #[test]
    fn only_a_card_asked_for_stops_the_run_where_it_cannot_serve() {
        // No card has so much memory: the same on a computer with a card and on one without.
        let need = Need {
            all: u64::MAX,
            largest: u64::MAX,
        };
        let card = |more: &str| card(&args(more), &need);
        assert!(card("--gpu 01:00.0").is_err());
        assert!(matches!(card(""), Ok((None, Some(_)))));
        assert!(matches!(card("--cpu"), Ok((None, None))));
    }

    #[test]
    fn the_summary_names_the_stations_that_served_and_the_days_that_lack() {
        let at = LatLon {
            lat: 48.35,
            lon: 11.79,
        };
        let place = Place {
            id: "MUC".to_owned(),
            name: "Munich".to_owned(),
            at,
        };
        let args = args("");
        let period = args.period().unwrap();
        let kept = || Download::kept(PathBuf::new());
        let station = |id: &str, km: f64| Station {
            id: id.to_owned(),
            name: id.to_uppercase(),
            km,
            files: Vec::new(),
        };
        let inputs = Inputs {
            days: BTreeMap::new(),
            absent: vec![period.last.day()],
            terrain: Vec::new(),
            geoid: kept(),
            registry: kept(),
            stations: vec![station("a", 1.0), station("b", 20.0), station("c", 30.0)],
        };
        // The nearest serves without a word, the second gave nothing.
        let weather = weather::Hours {
            weather: BTreeMap::new(),
            borrowed: BTreeMap::from([("c".to_owned(), 3)]),
        };
        let zone = Zone::of(at, period).unwrap();
        let rows = description(&args, &place, &inputs, &zone, &weather, period);
        let told = |what: &str| -> Vec<&str> {
            let rows = rows.iter().filter(|row| row[0] == what);
            rows.map(|row| row[1].as_str()).collect()
        };
        assert_eq!(told("Centre"), ["Munich, 48.3500 11.7900"]);
        assert_eq!(told("Radius"), ["100 km"]);
        assert_eq!(
            told("Weather station"),
            ["A, at 1 km", "C, at 30 km, for 3 hours the nearest lacks"]
        );
        assert_eq!(
            told("Day without positions"),
            ["2026-07-02, not published by adsb.lol"]
        );
        let cut = |inputs: &Inputs| {
            let rows = description(&args, &place, inputs, &zone, &weather, period);
            rows.iter().any(|row| row[0] == "Trips cut short")
        };
        assert!(cut(&inputs));
        let after = period.last.day().next();
        assert!(!cut(&Inputs {
            days: BTreeMap::from([(after, Vec::new())]),
            ..inputs
        }));
    }
}
