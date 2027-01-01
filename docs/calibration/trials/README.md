# What was tried after the calibration

On 2026-12-27: the calibrated tables (`--anp-data calibrated` today) put to the test at new airports, and two finer forms
tried, both set aside. The conclusions are in `docs/METHOD.md`, section 11. Each text file holds the rules, written before
the result, then the result as its script prints it; `airports.txt`, a statement, has no rule.

| File | Question | Answer |
|---|---|---|
| `airports.txt` | the gap at six airports, computed alike | the tables too low at all six, in both phases |
| `lisbon.txt`, `orly.txt` | two airports never compared; does Europe, or the distance, make the gap of Paris-CDG? | neither |
| `by_type.txt` | a value by type rather than by ANP aircraft? | no: 0.08 dB better on days left out, 0.01 on an airport left out, for 0.3 asked |
| `braking.txt` | does the braking make the gap? Seen at Gonesse, tested at Chicago | no |
| `speed.txt` | a correction of the approaches by the speed? | no: 0.12 dB better, for 0.3 asked |
| `amstelveen.txt` | Schiphol, a citizen's sensor | set aside after the result: see below |

**Amstelveen** was set aside once its result was known, not by a rule. The model is 14 dB over it, when it is under the
stations of the six airports; it varies by 12 dB from a day to another; and its passes hold 3 dB more in energy than in peak,
where the model expects 9: a sensor that hears the aircraft for some seconds only, masked, probably.

**Days never looked at**, kept for the exam of a new table, all in 2026:

- Paris-CDG: 01-11 13 15 16 21 24 25 27 29 31, 07-01 03 05 18 21 23 24 26 28 30 31;
- Minneapolis: 01-01 02 04 06 07 09 11 12 14 16 17 19 21 22, 07-01 03 05 07 08 09 19 22 24 26 28 30 31;
- Chicago: 07-01 03 05 06 08 09 11 13 15 16 18 19 22 23 25 26 29 31.

## Making it again

From the repository root, Python 3 alone. `TRIALS` is a folder outside git, which the scripts find by the variable of that
name; `TRIALS/calib` is the folder `W` of `../README.md`.

1. Steps 1 to 4 of `../README.md`, on the days of the learning and of the two exams, with `how-flown.patch` over
   `stations-only.patch`, on a commit from `41a1cd8` to `b8834a1`: the column `proxy` of the passes then holds the type,
   the ANP aircraft, the speed, the height, the distance beside, the rate of climb, the gain of speed, the thrust and
   the distance left. `by_type.py` wants the type and the ANP aircraft alone there. The pickles are `y_cdg`, `y_msp`,
   `y_hnd` and `y_ord`.
2. Orly: `orly_fetch.py` reads the events, kept in `data/noise-stations/orly`; the passes, with a radius of 16 km, go to
   `TRIALS/ory/passes`. Lisbon: the measures are in `data/noise-stations/lisbon`; a radius of 5 km, `TRIALS/lis/passes`.
   There too, the type and the ANP aircraft alone.
3. The passes with the speed, of the days named in `speed.txt`, go to `TRIALS/flown`.
4. Amstelveen: the files of sensor 69609 from archive.sensor.community go to `TRIALS/more/dnms`, the passes, with a radius of
   10 km, to `TRIALS/more/passes`.
5. Each script, without argument. The first run at an airport alone: two at once may read a weather file while it is
   downloaded.

Sources of the measures: Bruitparif (CDG and Orly); Data: Lisbon Finals (lisbonfinals.com), CC BY 4.0; the airport of
Minneapolis-Saint Paul (MACNOMS); the airport of Chicago-O'Hare; the Japanese ministry of transport (Haneda);
Sensor.Community (Amstelveen).
