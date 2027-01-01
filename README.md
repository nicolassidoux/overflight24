# overflight24

*GPU-accelerated aircraft noise maps, from real flights.*

![Map of the aircraft noise around Munich airport, loudest along the runways and the approaches](docs/munich.jpg)

*Munich airport, July 2026, cells of 100 m. Base map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors.*

Give it a place and some dates: overflight24 takes the tracks the aircraft broadcast there (ADS-B), computes the noise of each
flight on the ground, and makes one interactive HTML page. It shows the average levels (Lden, Lnight, LAeq), the number of
noisy passes a day, and how well the aircraft were received.

The maps follow the European method, ECAC Doc 29. They are estimates, usually a few decibels too low, and have no regulatory
value. Helicopters, gliders and most military aircraft are not counted.

## To read

- [Reading the colours](docs/COLOURS.md): what each colour means on the ground, by day and by night, and how many people
  it disturbs.
- [The method](docs/METHOD.md): how the noise is computed, and what the result is worth.
- [A note from the human co-author](docs/NOTE-FROM-COAUTHOR.md): this program was written by a human and an AI, and this is
  the human's side of it.

## Highlights

- **One map for each runway configuration.** The directions of take-off and landing are detected from the tracks themselves:
  see how the noise moves when the wind turns, and how often.
- **Checked against real microphones.** On request, the published noise tables (ANP) are corrected by 36,000 passes measured
  by noise stations in Paris, Minneapolis and Tokyo.
- **Honest about its blind spots.** Where the aircraft are poorly received, the map is hatched rather than falsely quiet.
- **The real weather and terrain**: hour by hour for the first, with the height of the ground for the second.
- **The same result everywhere**: graphics card or processor, Linux or Windows, down to the last bit.

## Install

Download the archive of your system from the [releases](https://github.com/nicolassidoux/overflight24/releases/latest), and
unpack it: the program is one file, `overflight`, with nothing else to install.

- **Linux**, 64 bits: a system of 2022 or later (glibc 2.34), with `curl`.
- **Windows** 10 or 11, 64 bits. The program is not signed: Windows may warn that it does not know its publisher.

It is used in a terminal. Where it is not in the `PATH`, type `./overflight` on Linux or `.\overflight` on Windows, from its
folder.

To build it instead, with [Rust](https://rustup.rs) and a C compiler: `cargo build --release`, which makes
`target/release/overflight`.

## Use

One day around Munich airport:

```
overflight MUC --from 2026-07-14 --to 2026-07-14
```

It tells what it will download and how long it will take, asks for a confirmation, then opens the page in your browser.

- **The place** is the IATA code of an airport, or a position such as `48.35,11.79`.
- **The dates** are in UTC, the last one included, and may have an hour: `2026-07-14T06`. The weather data come some three
  days late: choose older dates.
- **The disk**: some 4 GB for each day, plus the day after the last one. They are kept in `data/` for the next runs, whatever
  the place: the positions are those of the whole world.
- **The page** carries all it shows but the base map, which needs the Internet. It weighs some 5 to 15 MB by default, 40 to
  100 MB with cells of 100 m and 1 MB with cells of 1000 m; twice that with `--anp-data both`.

The most useful options:

| Option | |
|---|---|
| `--radius 50` | Radius of the map, in km (100 by default, 500 at most) |
| `--resolution 100` | Side of a cell, in m (250 by default): smaller is finer and slower |
| `--anp-data both` | Adds maps corrected by the measures of real noise stations |
| `--storage downloads` | Folder of the downloads (`data` by default) |
| `--output maps` | Folder of the page, which must exist (the current one by default) |
| `--no-browser` | Does not open the page at the end |
| `--yes` | Starts without asking for a confirmation: with `--no-browser`, for scripts and agents |

`overflight --help` lists them all. The graphics card is used if it supports OpenCL; otherwise the processor gives the same
result, more slowly. For a computer without such a card, `--cpu --fast` makes fine maps sooner, a little less exact.

Some places cannot be mapped, such as India, whose local time is not a whole number of hours from UTC:
[what is refused](docs/METHOD.md#2-data).

## Licence

The code is under the [MIT](LICENSE) licence. The credits of the data are at the end of each page.
