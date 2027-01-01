# The calibration of the noise tables

What `--anp-data calibrated` adds to the levels of the ANP tables, so that they come nearer what noise stations measured
(`docs/METHOD.md`, section 11). An estimate of the project, not the true noise of the aircraft. The tables of the directive
(`reference/cnossos-eu-anp`) are not touched, and by default this file is not used.

| Column of `calibration.csv` | What it is |
|---|---|
| `aircraft` | the ANP aircraft; the jets only, no propeller aircraft was measured |
| `departure_db`, `approach_db` | what is added to the peak and to the energy, in dB |
| `departure_passes`, `approach_passes` | the passes it rests on; 0: not measured, the median of the aircraft measured in that phase |
| `departure_airports`, `approach_airports` | where they were measured: Paris-CDG (CDG), Minneapolis-Saint Paul (MSP), Tokyo-Haneda (HND) |

Made on 2026-12-26, from 67 days of 2026: `docs/calibration`. Sources of the measures: Bruitparif, for Paris; the
Metropolitan Airports Commission, for Minneapolis; the Ministry of Land, Infrastructure, Transport and Tourism of Japan, for
Tokyo-Haneda.
