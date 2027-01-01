Written on 2026-12-26 before any gap between the present program and a measure was read.

LEARN  CDG: every day with an events file and positions (opened before); MSP: the 25 days with an events file; HND: 11-18, 11-21, 11-30, 12-11.
EXAM   days never opened, taken by the calendar alone:
  CDG 2026-01-09 01-12 01-23 01-26 01-30 07-02 07-19 07-22 07-25 07-29
  MSP 2026-01-03 01-08 01-13 01-18 07-02 07-06 07-21 07-25 07-29
  ORD (an airport never compared) 2026-07-02 07-07 07-14 07-21 07-28 08-05 09-02 10-07 10-14 11-17
Matching: that of passes.py (engine-final), unchanged. Groups well recorded (20 passes, 80 % recorded).
Form: one value by ANP aircraft and phase, the median of the gaps, opposite sign; decided on 2026-12-17.
Choices to make on LEARN only, by leaving out an airport: how to weigh the airports; what an aircraft without enough passes takes.
The exam is run once, with the table frozen.
ORD matching (ord.py) fixed 2026-12-26 before any pass was computed at Chicago.
82fd60908980eb6fa13fd1d8340bb35ec989727e7c2a5a10fd20f9c27ba4fd6e  reference/noise-calibration/calibration.csv
aca13ffd45a8cf9adc8c8bae348ec2e3b1c36d49099802d906a0aed21457e50b  /tmp/claude-1000/s/359044788563/scratchpad/work/fit.py
4468ea9ba487103f4f1b29065f149fa4ce7f67b8d453ed31012f859113f02a11  /tmp/claude-1000/s/359044788563/scratchpad/work/exam.py
dfca2e1d7a783ad965f0ecb09ef26968bb026dbcb18a3a8459f8b30b70ab9d5d  /tmp/claude-1000/s/359044788563/scratchpad/work/ord.py
8a258525bee1a91fa9191df22ccf314e51e2cb41beee67fb62d7161188e00734  /tmp/claude-1000/s/359044788563/scratchpad/work/gaps.py
frozen 2026-12-26T13:08:08+01:00: by airport, others the phase (jets only)

SECOND TABLE, 2026-12-26, after the review. Defect: on the 18 learning days whose next day is not on the disk, a trip is cut at midnight UTC, its
weight too light, not only in the last hour. Rule: on those days every departure from 10:00 UTC on is left out (no flight lasts 14 h or more,
but a few). Nothing else changes: same form, same weighing, same fallback, M28 of MSP left out as in OVER-64. Written before the second table was made.
SECOND EXAM, days never opened, every next day on the disk, by the calendar alone, run once:
  CDG 01-10 01-14 01-22 01-28 07-04 07-17 07-20 07-27 ; MSP 01-05 01-10 01-15 07-04 07-20 07-23 07-27 ; ORD 07-04 07-10 07-12 07-17 07-20 07-24 07-27 07-30
For Chicago the share of the matches that chance gives (clock moved by 7 min) is told beside.
448139e22daace1bab5a10053eef5339907b911410632f03130dfb3ae91b7b82  reference/noise-calibration/calibration.csv
57520ced331f1f6ba0c40bc1735a538e0d5c378ba290ce6bb42ad085a5a04c7e  /tmp/claude-1000/s/359044788563/scratchpad/work/fit.py
4468ea9ba487103f4f1b29065f149fa4ce7f67b8d453ed31012f859113f02a11  /tmp/claude-1000/s/359044788563/scratchpad/work/exam.py
