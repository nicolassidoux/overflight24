# How the calibration was made

Where `reference/noise-calibration/calibration.csv` comes from. What it is worth: `docs/METHOD.md`, section 11.

| Path | What it is |
|---|---|
| `rules.md` | the days, the matching and the choices, written before each result, with the SHA-256 of the tables and of the scripts as they were then (only their paths were changed since) |
| `fit2-table.txt`, `exam2-table.txt` | the gaps by airport and by aircraft behind the table, then its exam on days that had no part in it |
| `first-table.csv`, `fit1-first-table.txt`, `exam1-first-table.txt` | the first table, set aside: too high for the long trips |
| `scripts` | what computed them |
| `trials` | what was tried since, at new airports and in finer forms, and the days still kept for an exam |

The measures are not in git, the terms of the networks forbid publishing them: they are in `data/noise-stations/`, on the
computer of the author. What the scripts made from them was deleted, and can be made again. Sources of the measures: Bruitparif
(Paris); the Metropolitan Airports Commission (Minneapolis); the ministry of transport of Japan (Tokyo-Haneda); the airport of
Chicago-O'Hare.

## Making it again

The tag `engine-final` and the commits named below are of the history before the first release. The author keeps it, and it is not
published: only they can make the table again in this way.

From the repository root, Python 3 alone; some two hours, most of it for the passes. `W` is a folder to make, outside git, which the
scripts find by the variable `CALIBRATION`.

1. The matching is that of the former program: `git archive engine-final .claude/skills/reality-check docs/tickets/OVER-64/feasibility | tar x -C $W/old`,
   the folder `old` made before.
2. `points.py` writes the positions of the stations, `read_events.py` the measures of the days of the exams.
3. The passes: the program with `scripts/stations-only.patch`, which leaves the map out. The patch applies to the commits from
   `a6c06bc` to `b8834a1`, not to the program of today. It is run on the days of `rules.md` with `--points`, cells of 50 m, a
   radius of 21 km at Paris, 15 at Minneapolis, 42 at Tokyo and 19 at Chicago. The `-passes.csv` go to `$W/passes`.
4. `gaps.py <pickle> <airport> <folder of events> <days>` matches them (`ord.py <pickle> <days>` for Chicago), `fit.py hnd msp cdg` shows the gaps,
   `freeze.py` writes the table, `exam.py <table> y_cdg y_msp y_ord` judges it.

Every day of the two exams has been seen: another table needs other days.
