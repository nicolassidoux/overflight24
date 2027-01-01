# The substitutions of EASA

Which aircraft of the ANP tables stands for each aircraft, with a correction of its levels (`docs/METHOD.md`, section 6).
Source: the spreadsheet *ANP aircraft substitutions* of EASA, release of 2018-02-22, from
<https://www.easa.europa.eu/en/domains/environment/policy-support-and-research/aircraft-noise-and-performance-anp-data/anp-aircraft-substitutions>.
EASA authorises reproduction if the source is acknowledged (<https://www.easa.europa.eu/en/copyright-disclaimer>, read on
2026-12-26).

| Path | What it is |
|---|---|
| `by_code.csv` | the tab by ICAO code: the ANP aircraft proposed for each type |
| `by_configuration.csv` | the tab by certified configuration: its type, its variant, its ANP aircraft, its corrections in dB for a departure and for an approach |
| `extract.py` | the extraction, with the standard library of Python 3 |

Every row is kept, but only the columns that serve; each value is as the spreadsheet holds it. To make them again, download
the spreadsheet by hand (their site refuses programs), then from the repository root:

```
python3 -I reference/easa-substitutions/extract.py substitutions.xlsx reference/easa-substitutions
```
