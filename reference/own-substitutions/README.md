# The substitutions of the project

Which aircraft of the ANP tables stands for the types that the table of EASA (`reference/easa-substitutions`) lacks, with a
correction of its levels. It also replaces four entries of that table: AT72, AT73, AT75 and C130. The method and what it is
worth: `docs/METHOD.md`, section 6.

Source: the certified noise levels of EASA, jets (issue 54), heavy propeller (issue 52) and light propeller aeroplanes
(issue 55), from <https://www.easa.europa.eu/en/domains/environment/easa-certification-noise-levels>. EASA authorises
reproduction if the source is acknowledged (<https://www.easa.europa.eu/en/copyright-disclaimer>, read on 2026-12-26).

| Path | What it is |
|---|---|
| `by_code.csv` | for each type: its ANP aircraft, its corrections in dB for a departure and for an approach, the number of certified variants they are the mean of (0: the type is that ANP aircraft, not corrected) |
| `derive.py` | the choice of the ANP aircraft, made by hand, and the computation of the corrections, with the standard library of Python 3 |

The ANP aircraft were chosen by D29's criteria: kind, place and number of engines, then mass, thrust and certified levels.
The reason of each choice is beside it, in `derive.py`.
The proxy of a type of the same family is kept when EASA's table has one. Those that ask for a word:

- **Vision Jet**: one engine, for the two of the Eclipse 500; same mass.
- **Falcon 8X**: three engines, for the two of the CRJ900 that EASA gives the Falcon 7X.
- **C-130**: the Electra, whose engines are the civil version of its own.
- **PC-12, TBM**: one engine, for the two of the Cheyenne III. The Cessna 208, with one, is louder by 4.6 to 7.5 dB, and slow.
- **PC-6**: the Cessna 208, one engine too, for the Twin Otter, which has the engine of the PC-6 but two of them, and twice its mass.
  From the PC-6/B2-H4, some two thirds of those OpenSky names. By an overflight, the correction is the same, -1.6 dB.
- **TBM 850 and 900**: the levels of the TBM 700 N, their type certificate.

**Small propeller aeroplanes** are certified either at take-off or, the older ones, by an overflight: a type and its proxy
are always compared by the same. Modified variants are left aside, as most have a quieter propeller, but for the DA62, sold
with its own; so are the levels of 88 dB(A), the limit itself, taken for an entry by default.

**Light piston aeroplanes** have four ANP aircraft: with one engine the Cessna 172R (1 111 kg) and the Cessna 182H (1 270 kg),
with two the Twin Comanche (1 630 kg) and the Baron 58P (2 770 kg). The rules, ours:

- The nearest in mass, of as many engines. If it is over 5 dB away, the other one, if it is nearer.
- The ANP has nothing lighter nor quieter: the ultralights, the touring motor gliders, the two-seaters (Cessna 152,
  Tomahawk, Grumman AA-1, Wilga) and some twins (Diamond, Cessna T303) keep the nearest though it is 5 to 12 dB louder. So
  do the turboprops of Piper (5 to 8 dB); the Piaggio P.180 and the Bellanca Viking are 5 to 6 dB louder than their own.
  Their level is right where it was certified, under a climb at full power; the further from it, the less sure, and the
  descents most of all. It is nearer the truth than their absence.
- One engine for two: the P2006T, whose two engines have the power of one, is 3 dB from the Cessna 172R and 15 from the Baron.
- An ultralight without a certificate of its own takes the level of the certified version of its airframe (the Bristell NG5,
  the Remos G3, the Breezer, the EV-97).
- The levels at take-off if there are, as the maps are most sensitive to the climb. The overflight for the twins, as the two
  of the ANP have no level at take-off with their engines, but for those certified at take-off alone: they are compared with
  the Baron 58P of the next engine, as loud by an overflight (85.2 dB(A), the mean of six). The overflight too for the types
  on the Cessna 182H whose common variants have no other. The Cessna 172R has no overflight: the types on it rest on their
  variants certified at take-off, sometimes few (the DR300) and not the most common. The Husky has two levels at take-off,
  some 76 dB(A), and some 64 by an overflight: which one tells its noise best is not known.
- The Cessna 172R of the ANP has two levels at take-off, 71.0 and 76.3 dB(A), for one engine, one propeller and one mass: their
  mean is taken, so that every type it stands for is uncertain by some 2.5 dB.

`VARIANTS` tells on how many levels each rests. The types seen were done, a few rare ones aside. Left out:

- the military aircraft and the gliders, those with an engine to launch themselves included: a choice of the author;
- the ASK 16, 15 dB quieter than the nearest, and some rare types;
- without any level: the home-built, the ultralights without a certified version (Ikarus C42), the old Piper (Cub, Super Cub).

To make the table again, download the three spreadsheets by hand (the site refuses programs), and that of
`reference/easa-substitutions`, which gives the levels of the ANP aircraft. Then, from the repository root:

```
python3 -I reference/own-substitutions/derive.py <folder of the three> substitutions.xlsx reference/own-substitutions/by_code.csv
```
