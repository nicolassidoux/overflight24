---
name: check-levels
description: "Puts the levels of this repository to the test of real noise stations: the program computes the noise each aircraft should make at the place of a station near an airport, which is compared, pass by pass, with what the microphone heard. Load it when the author asks whether the levels are right, for a comparison with noise stations, or for the former reality check."
argument-hint: "[an airport, with days if wanted; by default, one of those that have a reader, drawn at random]"
---

# The levels against the noise stations

Target: $ARGUMENTS

The airports that have a reader: Paris-CDG (`CDG`), Paris-Orly (`ORY`), Minneapolis (`MSP`), Chicago-O'Hare (`ORD`), Tokyo-Haneda
(`HND`), Lisbon (`LIS`). If the target is empty, draw one, and tell the author which one:

```
shuf -n 1 -e CDG ORY MSP ORD HND LIS
```

For another airport, look for a network that gives its events one by one, or its levels second by second, and tell the author what
it would take: a reader in `stations.py`, and the terms of the network. Munich publishes totals only: it cannot be compared so.

**Brussels (`BRU`) is a candidate**, seen on 2027-01-01, without a reader yet. Brussels Environment gives the passes of aircraft one
by one, without an account, on [noisemonitoring.brussels](https://noisemonitoring.brussels) (menu "Stations Avions"): the station,
the instant of the peak to the second, its LAmax; with a CSV export, not tried. 2024-07-16 and 2025-07-15 are there. To settle first:

- the SEL is nearly always empty (1 pass of 75 had one, at the only station looked at): without it, only the peak can be compared;
- the terms of the network, not found;
- the places of the stations, and how the passes are told from the other sounds.

## The rules

- **The expectation is written first**: before any gap is read, write in the notes what should come out, and what would prove it
  wrong. A rule chosen after the result proves nothing.
- **It is a check, not a calibration**: the values of `reference/noise-calibration` are not moved to please an airport.
- **Some days are kept** for the exam of a future table (`docs/calibration/trials/README.md`). The scripts refuse them; only the
  author may open them.
- **The new system of Bruitparif is no argument**: the author set it aside (`docs/METHOD.md`, section 11).
- **The measures stay out of git**, and are never published: the terms of the networks forbid it. Their source is named wherever a
  figure of theirs is written.
- **A network is read slowly**, and a day once: what is on the disk is not read again.

## The steps

1. **Choose the days.** The list says those whose measures and positions are on the disk. Three days or more, some in winter and
   some in summer, give an interval; one day is a hint.

```
python3 .claude/skills/check-levels/stations.py CDG
```

   For days without measures: `stations.py CDG fetch <day>...` (not for Chicago nor Lisbon, whose files are put by hand). Bruitparif
   may withdraw a measure within a month: take older days. The positions of a missing day are some gigabytes: the program
   downloads them, for the day and for the next one.

2. **Write the expectation**, from the tables of `docs/METHOD.md`, section 11.

3. **Compute the passes** at the stations. The map does not matter here, so its cells are large; the official tables are enough,
   for the calibrated levels are the same with a value added. `points` gives the radius. One run for the days that follow each
   other; the first run alone, for two at once may read a weather file while it is downloaded.

```
python3 .claude/skills/check-levels/stations.py CDG points <scratchpad>/CDG.csv <day>...
nice -n 19 ionice -c3 target/release/overflight CDG --radius <radius> --resolution 1000 --from <day> --to <day> --yes --no-browser \
  --points <scratchpad>/CDG.csv --output <scratchpad>/CDG
```

4. **Compare**. The rules of the matching are at the head of the script.

```
python3 .claude/skills/check-levels/compare.py CDG <scratchpad>/CDG/*-passes.csv
```

   First, is the matching sound? By chance, few passes should find an event: at Chicago, whose events are given to the minute, some
   35 % do, at Lisbon some 20 %, for 10 % or less elsewhere: their figures by aircraft are weak. Then the gaps: model less measure, so negative when the model is too low.
   The energy counts more than the peak: the maps are made of it. Set it beside the table of section 11, of the same matching
   (but for Lisbon, whose background was taken out otherwise there: to 0.4 dB on the departures of 2026-11-17).
   A few days of one season are not the mean of a year.

5. **Explain** what stands out: an aircraft, a station, a day, a distance. The causes to look for: a station masked, or on a
   terrace; another sound; few passes; false positions (`.claude/skills/check-maps/trace.py`); a defect of ours. A cause is told
   as proven only when a prediction written before was right on other days. What was refuted already is in `docs/METHOD.md`,
   section 11: the braking, the distance, the continent.

## At the end

1. Tell the author, in plain words: the gap by airport and phase, official and calibrated, beside those already known; what stands
   out, with its explanation; what stays doubtful. Put the same in the notes, with the days that are now seen.
2. A defect of ours is corrected as in any ticket, and this comparison is made again. A change of the figures of
   `docs/METHOD.md`, or of the calibration, is for the author to decide.
