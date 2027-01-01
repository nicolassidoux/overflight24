---
name: check-maps
description: "The checking loop of the maps of this repository: read a map as an expert who looks for the error, explain each anomaly down to the raw data, correct the defects, and begin again until all is explained. Load it when the author asks to check, examine or review maps."
argument-hint: "[an airport, a place or a page; by default, an airport drawn at random among 100 large ones]"
---

# The checking loop of the maps

Target: $ARGUMENTS

If empty, draw an airport, and tell the author which one:

```
grep -v '#' .claude/skills/check-maps/airports.txt | tr ' ' '\n' | shuf -n 1
```

If its map is nearly empty, the receivers hear little there: say so, and draw another one.

The author leaves the loop to run on its own: go from one turn to the next without asking, corrections included. It works on `WIP`,
as any ticket.

## The rules

- **Every anomaly gets an explanation**: real noise, a defect of the data, a bug of ours, or a known limit (`docs/METHOD.md`,
  section 10). "Probably" is not one: the raw data are read before anything is said to be real or false.
- **A noise is never removed because it disturbs**, only when it is proven false (`docs/METHOD.md`, section 1).
- **A correction is a general rule**, never one for an aircraft or a place. Its thresholds say where they come from: published,
  chosen or measured. It comes with a test and with `docs/METHOD.md`.
- A defect found at one airport is looked for at others.

## Before the first turn

1. Read the notes on the review of the maps (memory): the defects already found, and what was left as it is.
2. Make the map, unless a page was given: 100 km, cells of 100 m, July then January, for the seasons. Take months whose
   positions are already in `data/adsb.lol`: these archives are of the whole world. The output goes in the scratchpad.
   Make them one after the other in the background, and **examine each as soon as it is written**, without waiting for the next.

## A turn

1. **Examine**, then look at the picture. The arguments are the page, the name of the results, and an older page to compare with:

```
python3 .claude/skills/check-maps/examine.py <page.html> <scratchpad>/<name> [<older page.html>]
```

   What to look for: isolated peaks, far from any runway above all; straight lines and sharp edges; places strangely quiet;
   numbers of movements, directions of the runways and areas that are not plausible; what differs between July and January,
   between a flow and another. The calibrated map is the same computation with other levels: a look is enough.
2. **Find who**: a run with cells of 1000 m gives every pass heard at the peaks. An isolated peak is often one single pass.

```
nice -n 19 ionice -c3 target/release/overflight <place> --radius 100 --resolution 1000 --from ... --to ... --yes --no-browser \
  --points <scratchpad>/<name>.csv --output <scratchpad>/points
```

3. **Read what the aircraft really sent**, all those of a day at once, for each archive is read whole:

```
python3 -I .claude/skills/check-maps/trace.py 2026-07-25,a195ac,17:28:38 [day,address,time...]
```

4. **Explain and sort**: real, defect of the data, bug, known limit.
5. **Correct** the defects and the bugs.
6. **Check**, on the days concerned alone and with cells of 1000 m first: the defect is gone, the rest of the map has not moved
   (`examine.py` with the older page), and the gaps with the noise stations hold (`/check-levels`).

## When to stop

When every anomaly seen is explained and none asks for a correction any more. Say what stays doubtful.

**If a map led to a correction of the method, even one, run the whole skill again** once it is made and checked, on another airport
drawn at random: the new rule may have defects of its own, and what it hid may show. Until a run corrects nothing of the method.

## At the end

1. The checks and the review of `CLAUDE.md`: the loop is one ticket, whatever its number of turns.
2. Make again the maps that the corrections touch, and examine them.
3. Tell the author, by airport: what was found, with its explanation; what is corrected, left as it is, or doubtful. Put the same
   in the notes.
4. The ticket is closed only when the author asks.
