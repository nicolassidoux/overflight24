# Reading the colours

The three maps of levels, Lden, Lnight and LAeq, share the same colours, but the same colour does not mean the same thing on
each. The [other maps](#the-other-maps) have colours of their own.

The levels shown are usually a few decibels too low ([why](METHOD.md#10-what-the-result-is-worth)): near the limit of a
colour, the next one may be the right one.

## The Lden: the whole day

An average of the whole period, in which the evening counts 5 dB more and the night 10 dB more. On the ground, roughly:

| Colour | Lden, in dB | Passes | People highly annoyed |
|---|---|---|---|
| ![Grey](colours/grey.svg) | under 30 | About 1 a day, faint | Not studied |
| ![Green](colours/green.svg) | 30 to 35 | About 2 a day, faint | Not studied |
| ![Yellow](colours/yellow.svg) | 35 to 40 | About 15 a day, hardly ever over 60 dB | 1 % or less |
| ![Orange](colours/orange.svg) | 40 to 45 | About 50 a day, a few of them over 60 dB | 1 to 9 % |
| ![Red](colours/red.svg) | 45 to 55 | About 150 a day, one every 7 minutes or so; 30 over 60 dB | 9 to 27 % |
| ![Purple](colours/purple.svg) | over 55 | About 300 a day, one every 3 or 4 minutes; most over 60 dB | over 27 % |

The two lines drawn on the map:

- **45 dB** (dashed) is the level the [WHO](https://www.who.int/europe/publications/i/item/9789289053563) has recommended not to
  exceed since 2018: from there, about one person in ten is highly annoyed.
- **55 dB** (solid) is the level from which a [European directive](https://eur-lex.europa.eu/eli/dir/2002/49/oj) (2002/49/EC)
  requires noise to be mapped. It does not say why.

**The passes** are those of 50 dB(A) or more outdoors, about a quiet conversation; 60 dB(A) is a normal one. They are
medians, 100 km around Munich in July 2026, with cells of 250 m and the official noise tables: the same colour can hide
three times fewer or three times more. They are averages too: with the wind, a day can be almost silent and the next one
full, which the maps by runway configuration show.

**The annoyance** is subjective: it depends on the person, the hour, the home. The figures come from surveys around airports,
gathered in [a review of the studies](https://doi.org/10.3390/ijerph14121539) (Guski, Schreckenberg and Schuemer, 2017) made for
the [guidelines of the WHO](https://iris.who.int/handle/10665/279952) (2018, table 30), and vary much from one airport to
another. They begin at 40 dB: under it, the figure is our guess. They tell the share of the people who say they are highly
annoyed, not what you will feel.

## The Lnight: the night alone

The average from 23:00 to 07:00, with nothing added. The same colour is therefore more serious than on the Lden:

| Colour | Lnight, in dB | People whose sleep is highly disturbed |
|---|---|---|
| ![Grey](colours/grey.svg) | under 30 | Not studied |
| ![Green](colours/green.svg) | 30 to 35 | Not studied |
| ![Yellow](colours/yellow.svg) | 35 to 40 | 11 % or less |
| ![Orange](colours/orange.svg) | 40 to 45 | 11 to 15 % |
| ![Red](colours/red.svg) | 45 to 55 | 15 to 26 % |
| ![Purple](colours/purple.svg) | over 55 | over 26 % |

The lines are at 40 dB (dashed), the level the WHO recommends not to exceed at night, and at 50 dB (solid), from which the European
directive requires noise to be mapped. The figures come from the same guidelines (table 32): they are what people say of their
own sleep, and are less certain than those of the annoyance.

## The LAeq: the plain average

The average of the whole period, with nothing added for the evening or the night. It is the closest to physics, but has no
line drawn and no survey here. Around Munich it is some 4 dB under the Lden: the same colour stands for more noise.

## The other maps

**The passes a day**, at or above 50, 55, 60, 65 or 70 dB(A), go from pale yellow to dark blue: the darker, the more passes.
Grey: none. The lines are at 5, 20, 50 and 100 passes a day.

**The reception of the aircraft** tells where the map can be trusted, not where it is noisy: an aircraft that no receiver
hears is not on the map.

| Colour | Reception |
|---|---|
| Blue | Good, down to near the ground |
| Pale blue | Fair: a part of the aircraft are lost near the ground |
| Orange | Poor: half of the aircraft or more are lost near the ground |
| Brown | Poor even in altitude |
| White, hatched | Not known: too few aircraft low enough to tell |

On the maps of the noise, the places where the reception is poor or not known are hatched: the levels may be too low there.
