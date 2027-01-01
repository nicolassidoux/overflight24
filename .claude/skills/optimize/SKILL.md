---
name: optimize
description: "The optimisation loop of this repository: profile the program, correct what costs, check that the pages keep the same bytes, and begin again until nothing reasonable is left. Load it when the author asks to optimise, to profile, or to run the loop again."
argument-hint: "[what to optimise: --fast, --cpu, the reading of the positions... by default, the normal run with the graphics card]"
---

# The optimisation loop

Target: $ARGUMENTS (if empty, the normal run, with the graphics card).

The author leaves the loop to run on its own: go from one turn to the next without asking. It works on `WIP`, as any ticket.

## The rules

- **Only the code is optimised.** The method and the precision do not move: the page keeps the same bytes.
- **An idea that costs precision stays out of the loop.** It is told to the author apart, with its gain and its error: it could only
  go into `--fast`, and only for a large gain.
- **A gain must be worth its code.** The simplest change first; one lead at a time; what is not worth it is undone, and noted.
- Compare processor times rather than durations: the author often uses the computer meanwhile. Two runs at once, or a run
  already under way, falsify both.

## Before the first turn

1. Read the notes on optimisation (memory): what was gained, tried or set aside. Do not try it again unless the code has changed.
2. `cat /proc/sys/kernel/perf_event_paranoid`: above 1, `samply` cannot run. Ask the author to type
   `! sudo sysctl kernel.perf_event_paranoid=1` (it lasts until the next start).
3. Build the reference outside the repository, with the names of the functions, and keep a copy of it:

```
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_TARGET_DIR=<scratchpad>/target
nice -n 19 ionice -c3 cargo build --release && cp <scratchpad>/target/release/overflight <scratchpad>/base
```

4. Run it on the reference case, and keep its page and its times: Munich, one day, cells of 250 m. The archives of
   14 to 17 July 2026 are in `data/`. Take four days for the reading or the card, cells of 100 m for the end of a pass.

```
nice -n 19 ionice -c3 /usr/bin/time -f "%e s, %U s of processor" <scratchpad>/base MUC --resolution 250 \
  --from 2026-07-14 --to 2026-07-14 --yes --no-browser --output <scratchpad>/out/base
```

## A turn

1. **Profile.** The program itself tells the processors busy and the memory of each step, and how busy the card was.

```
nice -n 19 ionice -c3 samply record --save-only --unstable-presymbolicate -r 500 -o <scratchpad>/p.json.gz -- <the run>
python3 -I .claude/skills/optimize/profile.py <scratchpad>/p.json.gz [function whose callers are wanted...]
nice -n 19 ionice -c3 heaptrack -o <scratchpad>/heap <the run, with cells of 1000 m: it is slow>
nice -n 19 heaptrack_print -f <scratchpad>/heap.zst -n 12 -s 3
```

2. **Choose** what costs the most and seems avoidable: work done twice or for nothing, copies, allocations in a loop, a step on
   one core, a card or a core that waits for the other.
3. **Correct** it.
4. **Measure and compare**: `cmp` of the page with that of the reference, then the times. Kept or undone, on these figures.

Traps: with several copies of the sources in one `CARGO_TARGET_DIR`, touch the sources or the build may be an old one. For the
reading, a month does not fit in memory: put the archives out of the cache first (`posix_fadvise`, `DONTNEED`, no root needed).

## When to stop

When a profile shows only work that is needed, or gains too small for the code they ask. Say so; do not look for a turn more.

## At the end

1. Compare with the reference on other cases: several days; Innsbruck (`INN`), where the relief uses other parts of the code
   than the plain of Munich; `--cpu`; `--cpu --fast`.
2. The checks and the review of `CLAUDE.md`: the loop is one ticket, whatever its number of turns.
3. Measure again the durations written in `docs/METHOD.md` and in `src/inputs.rs`, if they moved.
4. Tell the author, in a table, before and after; what was set aside, and why. Put the same in the notes.
5. The ticket is closed only when the author asks.
