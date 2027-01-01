# The ANP data of the directive

Tables I-1 to I-4 and I-6 to I-10 of Appendix I of Annex II of **Directive (EU) 2015/996**, as amended by **Delegated
Directive (EU) 2021/1226**: the noise and performance data of the aircraft, built into the program (`docs/METHOD.md`,
section 2). Source: the Official Journal of the European Union, from the texts of EUR-Lex in English; the extraction is
the project's. Commission Decision 2011/833/EU allows these data to be reused, the source cited.

| Path | What it is |
|---|---|
| `I-<n>_<table>.csv` | one table each, as amended in 2021: UTF-8, `,` separated, LF line ends; the header of the directive; each value as the directive writes it, in its units, only the notation of the numbers made plain |
| `description.toml` | the description of the extraction: the two texts and their SHA-256, the versions of the script and of its tools, the SHA-256 and the rows of each file, the choices, the counts, the keys held twice |
| `scripts/extract.py` | the extraction: Python 3, its standard library, and poppler's `pdftotext` |
| `scripts/check.py` | the independent checker: another reading of the two texts, with pdfminer.six, which shares no code with the extraction |
| `scripts/requirements.txt` | the packages of the checker |

The files are made once, by the project; a user never runs the scripts. The program trusts the files: it compares them
neither with the description nor with the texts.

## Making and checking again

The two texts, as EUR-Lex publishes them: `CELEX_32015L0996_EN.pdf` and `CELEX_32021L1226_EN.pdf` (their SHA-256 are
in the description). From the repository root, in a virtual environment outside the tree:

```
python3 -I reference/cnossos-eu-anp/scripts/extract.py CELEX_32015L0996_EN.pdf CELEX_32021L1226_EN.pdf reference/cnossos-eu-anp
python -m pip install -r reference/cnossos-eu-anp/scripts/requirements.txt
python -I reference/cnossos-eu-anp/scripts/check.py CELEX_32015L0996_EN.pdf CELEX_32021L1226_EN.pdf reference/cnossos-eu-anp
```

The extraction stops, saying where, at whatever it cannot be sure of. The checker prints a line for each table and a
closing line; it compares every cell of every file and every count of the description with what it read.
