"""Derives the corrections of the types that the table of EASA lacks from the certified noise levels of EASA.

Usage: python3 -I derive.py <folder of the spreadsheets of certified levels> <substitutions.xlsx> <output.csv>
"""

import csv
import re
import sys
import xml.etree.ElementTree as ElementTree
import zipfile
from pathlib import Path
from statistics import mean, median

MAIN = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
# Of each measure: its spreadsheet, then the columns of its levels. A propeller aeroplane under 8 618 kg has one level, that of
# the take-off (chapter 10) or the older one of an overflight (chapter 6): the two do not compare.
JETS = ("MAdB_JETS_20261112_.xlsx", ("Z", "AC", "AF"))
HEAVY = ("MAdB_Heavy_Prop_20261029_.xlsx", ("AD", "AG", "AJ"))
TAKE_OFF = ("MAdB_Light_Prop_20261029_.xlsx", ("AJ",))
OVERFLIGHT = ("MAdB_Light_Prop_20261029_.xlsx", ("AG",))
# In dB(A). Many variants are entered at this very value, the limit: not taken for a measure.
LIMIT = 88.0

# The rows of an aircraft are those whose cells match, by the letters of their columns: H, the designation of the type
# certificate; I, the popular name; O or P, the engine; L, the mass in kg
# (of a propeller aeroplane); J, the modifications of a light one.
# ANP aircraft whose certified level is not in the table of EASA.
PROXIES = {
    ("ATR72", HEAVY): {"H": r"ATR 72-212A", "P": r"PW127F", "L": r"23000"},
    ("CNA208", TAKE_OFF): {"H": r"208B", "O": r"PT6A-114", "L": r"3969"},
    # No level of its engine at take-off: that of the next one, whose overflight is as loud.
    ("PA42", TAKE_OFF): {"H": r"PA-42-720", "O": r"PT6A-61", "L": r"5080"},
    ("1900D", TAKE_OFF): {"H": r"1900D", "L": r"7688"},
    ("CNA441", OVERFLIGHT): {"H": r"441", "O": r"TPE331-8-.*"},
    ("DHC6", OVERFLIGHT): {"H": r"DHC-6-300", "O": r"PT6A-27"},
    ("DO228", OVERFLIGHT): {"H": r"Dornier 228-202"},
    # Two levels, 71.0 and 76.3, for the same engine, propeller and mass: their mean.
    ("CNA172", TAKE_OFF): {"H": r"172R", "O": r"IO-360-L2A"},
    ("CNA182", TAKE_OFF): {"H": r"182H", "O": r"O-470-R"},
    ("CNA182", OVERFLIGHT): {"H": r"182H", "O": r"O-470-R"},
    ("PA30", OVERFLIGHT): {"H": r"PA-30", "O": r"IO-320-B1A"},
    ("BEC58P", OVERFLIGHT): {"H": r"58P", "O": r"TSIO-520-LB?"},
    # No level of its engine at take-off: that of the next one, whose overflight is as loud.
    ("BEC58P", TAKE_OFF): {"H": r"58P", "O": r"TSIO-520-WB"},
}

# Types: designator, ANP aircraft, measure, rows; then why this ANP aircraft, chosen by hand.
TYPES = [
    # Jets.
    ("A19N", "A319-131", JETS, {"H": r"A319-1[57]\dN"}),  # the same airframe with older engines
    ("A337", "A330-343", JETS, {"H": r"A330-743L"}),  # the same family
    ("A338", "A330-343", JETS, {"H": r"A330-841"}),  # the same family, older engines
    ("A339", "A330-343", JETS, {"H": r"A330-941"}),  # the same airframe with older engines
    ("B461", "BAE146", JETS, {"H": r"BAe 146 Series 100.*"}),  # the same family, a little longer
    ("B462", "BAE146", JETS, {"H": r"BAe 146 Series 200.*"}),  # the aircraft itself, all variants
    ("B463", "BAE300", JETS, {"H": r"BAe 146 Series 300.*"}),  # the aircraft itself, all variants
    ("B39M", "7378MAX", JETS, {"H": r"737-9"}),  # the same family, a little shorter
    ("B78X", "7878R", JETS, {"H": r"787-10"}),  # the same family, a little shorter
    ("C25M", "CNA525C", JETS, {"H": r"525", "I": r"Citation M2"}),  # the same family, heavier
    ("C68A", "CNA680", JETS, {"H": r"680A"}),  # the aircraft it was drawn from
    ("C700", "CNA750", JETS, {"H": r"700"}),  # same maker, two engines at the tail, near mass
    ("CL35", "CL600", JETS, {"H": r"BD-100-1A10", "I": r"Challenger 350"}),  # same maker; that EASA gives the CL30
    ("E290", "EMB190", JETS, {"H": r"ERJ 190-300"}),  # the same family with older engines
    ("E295", "EMB195", JETS, {"H": r"ERJ 190-400"}),  # the same family with older engines
    ("E35L", "EMB145", JETS, {"H": r"EMB-135BJ"}),  # the same family
    ("E550", "CNA750", JETS, {"H": r"EMB-550"}),  # two engines at the tail, near mass
    ("FA6X", "GV", JETS, {"H": r"Falcon 6X"}),  # two engines at the tail, long range, near mass
    ("FA8X", "CRJ9-ER", JETS, {"H": r"Falcon 7X", "I": r"Falcon 8X"}),  # that EASA gives the Falcon 7X
    ("GA5C", "GV", JETS, {"H": r"GVII-G500"}),  # same maker, near mass
    ("GA6C", "GV", JETS, {"H": r"GVII-G600"}),  # same maker, near mass
    ("GA7C", "GV", JETS, {"H": r"GVIII-G700"}),  # same maker, the nearest in mass
    ("GA8C", "GV", JETS, {"H": r"GVIII-G800"}),  # same maker, the nearest in mass
    ("GL7T", "GV", JETS, {"H": r"BD-700-2A12"}),  # two engines at the tail, long range, the nearest in mass
    ("J328", "CNA680", JETS, {"H": r"Dornier 328-300"}),  # engines of the same family, though at the tail
    ("LJ40", "LEAR35", JETS, {"H": r"Learjet Model 45", "I": r"Learjet 40"}),  # same maker, near mass
    ("LJ75", "LEAR35", JETS, {"H": r"Learjet Model 45", "I": r"Learjet 75"}),  # same maker, near mass
    ("PC24", "CNA525C", JETS, {"H": r"PC-24"}),  # two engines at the tail, near mass
    ("SF50", "ECLIPSE500", JETS, {"H": r"SF50"}),  # one engine for two, but the same mass
    # Large propeller aeroplanes.
    ("AT72", "ATR72", HEAVY, {"H": r"ATR 72-20[12]"}),  # the same airframe, older propellers
    ("AT73", "ATR72", HEAVY, {"H": r"ATR 72-21[12]"}),  # the same airframe, older propellers
    ("AT75", "ATR72", HEAVY, {"H": r"ATR 72-212A", "P": r"(PW127[FMN](, )?)+"}),  # the aircraft itself, all variants
    ("AT76", "ATR72", HEAVY, {"H": r"ATR 72-212A"}),  # the aircraft itself, all variants
    ("C130", "L188", HEAVY, {"H": r"L382G"}),  # four engines, the civil version of its own
    ("F50", "DHC830", HEAVY, {"H": r"F27 Mark 050"}),  # two engines, near mass
    # Small turboprops.
    ("AC90", "CNA441", OVERFLIGHT, {"H": r"690[A-D]?"}),  # two engines, near mass
    ("AC95", "CNA441", OVERFLIGHT, {"H": r"695A?"}),  # two engines, near mass
    ("AN28", "1900D", TAKE_OFF, {"H": r"PZL M28 05"}),  # two engines, near mass
    ("B350", "PA42", TAKE_OFF, {"H": r"B300C?"}),  # two engines, near mass
    ("BE10", "CNA441", OVERFLIGHT, {"H": r"[AB]100"}),  # two engines, near mass
    ("BE20", "PA42", TAKE_OFF, {"H": r"B?200.*"}),  # two engines, near mass
    ("BE9L", "PA42", TAKE_OFF, {"H": r"C90.*"}),  # two engines, near mass
    ("BE9T", "PA42", TAKE_OFF, {"H": r"F90"}),  # two engines, near mass
    ("C425", "CNA441", OVERFLIGHT, {"H": r"425"}),  # the same family, a little lighter
    ("CD2", "PA42", TAKE_OFF, {"H": r"Seastar CD 2"}),  # two engines, near mass
    ("EPIC", "PA42", TAKE_OFF, {"H": r"E1000"}),  # as the PC-12
    ("F406", "CNA441", OVERFLIGHT, {"H": r"F 406"}),  # same maker, two engines, near mass
    ("JS31", "DO228", OVERFLIGHT, {"H": r"Jetstream 3100"}),  # two engines, near mass
    ("JS32", "DO228", OVERFLIGHT, {"H": r"Jetstream 3200"}),  # two engines, near mass
    ("K100", "CNA208", TAKE_OFF, {"H": r"Kodiak 100"}),  # one engine, high wing, near mass
    ("M28", "1900D", TAKE_OFF, {"H": r"PZL M28 05"}),  # another designator of the AN28
    ("M600", "PA42", TAKE_OFF, {"H": r"PA-46-600TP"}),  # as the PC-12
    ("M700", "PA42", TAKE_OFF, {"H": r"PA-46-701TP"}),  # as the PC-12
    ("MU2", "PA42", TAKE_OFF, {"H": r"MU-2B-.*"}),  # two engines, near mass
    ("P180", "PA42", TAKE_OFF, {"H": r"P\.180 .*"}),  # two engines, near mass; its pusher propellers are louder
    ("P46T", "PA42", TAKE_OFF, {"H": r"PA-46-500TP"}),  # as the PC-12
    ("P750", "CNA208", TAKE_OFF, {"H": r"750XL"}),  # one engine, near mass
    ("PAY1", "PA42", TAKE_OFF, {"H": r"PA-31T1"}),  # the same family
    ("PAY2", "PA42", TAKE_OFF, {"H": r"PA-31T"}),  # the same family
    ("PC12", "PA42", TAKE_OFF, {"H": r"PC-12.*"}),  # one engine for two; the CNA208 is louder and slow
    ("PC6T", "CNA208", TAKE_OFF, {"H": r"PC-6/B2-H4"}),  # one engine, high wing, slow
    ("TBM7", "PA42", TAKE_OFF, {"H": r"TBM ?700 [ABC].*"}),  # as the PC-12
    ("TBM8", "PA42", TAKE_OFF, {"H": r"TBM ?700 N"}),  # as the PC-12
    ("TBM9", "PA42", TAKE_OFF, {"H": r"TBM ?700 N"}),  # as the PC-12
    ("BE30", "CNA441", OVERFLIGHT, {"H": r"300(LW)?"}),  # two engines; over 5 dB from the PA42
    ("BE99", "DHC6", OVERFLIGHT, {"H": r"99"}),  # two engines, near mass
    ("SC7", "DO228", OVERFLIGHT, {"H": r"SC-7 .*"}),  # two engines, near mass
    ("SW3", "DO228", OVERFLIGHT, {"H": r"SA226-T(\(B\))?"}),  # two engines, near mass
    ("SW4", "DO228", OVERFLIGHT, {"H": r"SA227-(AC|BC|CC|DC)"}),  # two engines, near mass
    # One piston engine, under 1 200 kg: the CNA172, of 1 111 kg. The ANP has none lighter: over 5 dB below, kept.
    ("A210", "CNA172", TAKE_OFF, {"H": r"AT01.*"}),  # two seats, 750 to 800 kg
    ("AA5", "CNA172", TAKE_OFF, {"H": r"AA-5[AB]?|AG-5B"}),  # four seats, 1 000 to 1 090 kg
    ("AAT3", "CNA172", TAKE_OFF, {"H": r"AT-3.*"}),  # two seats, 580 to 630 kg
    ("B209", "CNA172", TAKE_OFF, {"H": r"Bölkow BO 209.*"}),  # two seats, 760 to 820 kg
    ("BE23", "CNA172", TAKE_OFF, {"H": r"[ABC]?23.*"}),  # four seats, 920 to 1 160 kg
    ("BL8", "CNA172", TAKE_OFF, {"H": r"8[GK].*"}),  # high wing, two seats, some 850 kg
    ("BR23", "CNA172", TAKE_OFF, {"H": r"Bristell B23.*"}),  # two seats, 750 kg
    ("BREZ", "CNA172", TAKE_OFF, {"H": r"B600"}),  # two seats, 600 kg; the certified version of the ultralight
    ("C150", "CNA172", TAKE_OFF, {"H": r"(F|A|FA|FRA)?150[A-N]?"}),  # same maker, two seats, 725 kg
    ("C152", "CNA172", TAKE_OFF, {"H": r"(F|A|FA)?152"}),  # same maker, two seats, 760 kg
    ("C172", "CNA172", TAKE_OFF, {"H": r"(F|P|FP|R|FR)?172[A-S]?"}),  # the aircraft itself, all variants
    ("C177", "CNA172", TAKE_OFF, {"H": r"177[AB]?"}),  # same maker, 1 070 to 1 130 kg
    ("CH7B", "CNA172", TAKE_OFF, {"H": r"7GC.*"}),  # high wing, two seats, 820 kg
    ("CP10", "CNA172", TAKE_OFF, {"H": r"CAP10.*"}),  # two seats, 830 kg
    ("CRUZ", "CNA172", TAKE_OFF, {"H": r"PS-28.*"}),  # two seats, 600 kg
    ("DA40", "CNA172", TAKE_OFF, {"H": r"DA 40.*"}),  # four seats, 980 to 1 280 kg
    ("DIMO", "CNA172", TAKE_OFF, {"H": r"(H|HK) 36.*"}),  # a motor glider that cruises with its engine, 770 to 930 kg
    ("DR22", "CNA172", TAKE_OFF, {"H": r"DR 22[01].*"}),  # two to four seats, 700 to 960 kg
    ("DR30", "CNA172", TAKE_OFF, {"H": r"DR 3.*"}),  # four seats, 840 to 1 070 kg
    ("DR40", "CNA172", TAKE_OFF, {"H": r"DR 400.*"}),  # four seats, 800 to 1 150 kg
    ("DV20", "CNA172", TAKE_OFF, {"H": r"DA20.*|DV 20.*"}),  # two seats, 730 to 800 kg; no lighter ANP aircraft
    ("E300", "CNA172", TAKE_OFF, {"H": r"EA 300.*"}),  # one or two seats, 820 to 950 kg; 300 hp
    ("ECHO", "CNA172", TAKE_OFF, {"H": r"P-92.*"}),  # high wing, two seats, 540 to 600 kg
    ("EV97", "CNA172", TAKE_OFF, {"H": r"EV-97.*"}),  # two seats, 580 kg; the certified version of the ultralight
    ("EVSS", "CNA172", TAKE_OFF, {"H": r"SportStar.*"}),  # two seats, 600 kg
    ("FDCT", "CNA172", TAKE_OFF, {"H": r"CTLS.*"}),  # high wing, two seats, 600 kg
    ("G109", "CNA172", TAKE_OFF, {"H": r"G109B?"}),  # a motor glider that cruises with its engine, 800 to 850 kg
    ("G115", "CNA172", TAKE_OFF, {"H": r"G115[A-E]?2?"}),  # two seats, 850 to 990 kg
    ("G3", "CNA172", TAKE_OFF, {"H": r"Remos GX"}),  # that of the GX, which came after it
    ("GX", "CNA172", TAKE_OFF, {"H": r"Remos GX"}),  # high wing, two seats, 600 kg
    ("HR20", "CNA172", TAKE_OFF, {"H": r"HR200.*"}),  # two seats, 780 to 800 kg
    ("HUSK", "CNA172", TAKE_OFF, {"H": r"A-1.*"}),  # two seats, 820 to 1 000 kg; the overflights are far quieter
    ("LA4", "CNA172", TAKE_OFF, {"H": r"LA-4-200"}),  # 1 180 kg; an amphibian
    ("LXR", "CNA172", TAKE_OFF, {"H": r"Elixir"}),  # two seats, 630 to 700 kg
    ("M5", "CNA172", TAKE_OFF, {"H": r"M-5.*"}),  # high wing, four seats, 1 040 to 1 130 kg
    ("M7", "CNA172", TAKE_OFF, {"H": r"M[XT]*-7.*"}),  # high wing, four seats, 1 000 to 1 250 kg
    ("NG5", "CNA172", TAKE_OFF, {"H": r"Bristell B23.*"}),  # the ultralight of the same airframe as the B23, 600 kg
    ("P208", "CNA172", TAKE_OFF, {"H": r"P2008.*"}),  # high wing, two seats, 650 kg; no lighter ANP aircraft
    ("P28A", "CNA172", TAKE_OFF, {"H": r"PA-28-1[4-8].*"}),  # 890 to 1 160 kg; the ANP's own cannot be used
    ("PA25", "CNA172", TAKE_OFF, {"H": r"PA-25.*"}),  # one seat, 990 to 1 320 kg
    ("PIVI", "CNA172", TAKE_OFF, {"H": r"Virus SW 121.*"}),  # high wing, two seats, 600 kg
    ("PRIM", "CNA172", TAKE_OFF, {"H": r"BS 115"}),  # two seats, 750 kg
    ("R200", "CNA172", TAKE_OFF, {"H": r"R2\d\d\d.*"}),  # two seats, 760 to 900 kg
    ("R90R", "CNA172", TAKE_OFF, {"H": r"R 90.*"}),  # 1 350 kg, but over 5 dB from the CNA182
    ("RALL", "CNA172", TAKE_OFF, {"H": r"MS 8[89].*|Rallye.*"}),  # 770 to 1 250 kg
    ("RF5", "CNA172", TAKE_OFF, {"H": r".*RF 5.*"}),  # a motor glider that cruises with its engine, 650 to 700 kg
    ("SD4", "CNA172", TAKE_OFF, {"H": r"Viper.*"}),  # two seats, 600 kg
    ("SF25", "CNA172", TAKE_OFF, {"H": r"SF 25.*"}),  # a motor glider that cruises with its engine, 490 to 690 kg
    ("SIRA", "CNA172", TAKE_OFF, {"H": r"P2002.*"}),  # two seats, 580 to 620 kg
    ("SKAR", "CNA172", TAKE_OFF, {"H": r"Sky Arrow.*"}),  # two seats, 600 to 710 kg
    ("TFUN", "CNA172", TAKE_OFF, {"H": r"Taifun.*"}),  # a motor glider that cruises with its engine, 820 to 850 kg
    ("TWEN", "CNA172", TAKE_OFF, {"H": r"P-2010.*"}),  # high wing, four seats, 1 160 kg
    ("WT9", "CNA172", TAKE_OFF, {"H": r"WT9.*"}),  # two seats, 600 kg
    # One piston engine, heavier: the CNA182, of 1 270 kg.
    ("AC11", "CNA182", TAKE_OFF, {"H": r"11[24].*"}),  # 1 200 to 1 500 kg
    ("BE33", "CNA182", TAKE_OFF, {"H": r"35-C33A?|[A-G]?33[AC]?"}),  # 1 380 to 1 550 kg
    ("BE35", "CNA182", TAKE_OFF, {"H": r"[A-Z]? ?35[AB]?"}),  # 1 320 to 1 630 kg
    ("BE36", "CNA182", TAKE_OFF, {"H": r"[AG]?36"}),  # some 1 650 kg
    ("C180", "CNA182", TAKE_OFF, {"H": r"180[A-K]?"}),  # same maker, the CNA182 with a tail wheel
    ("C182", "CNA182", TAKE_OFF, {"H": r"F?182[A-T]?"}),  # the aircraft itself, all variants
    ("C185", "CNA182", TAKE_OFF, {"H": r"A?185[A-F]?"}),  # same maker, some 1 500 kg
    ("C240", "CNA182", TAKE_OFF, {"H": r"T240"}),  # 1 630 kg
    ("C72R", "CNA182", TAKE_OFF, {"H": r"172RG"}),  # same maker, 1 200 kg, retractable gear
    ("C77R", "CNA182", TAKE_OFF, {"H": r"F?177RG"}),  # same maker, 1 270 kg
    ("C82S", "CNA182", TAKE_OFF, {"H": r"T182T?|182S"}),  # the same family; the registers put the 182S there too
    ("C82T", "CNA182", TAKE_OFF, {"H": r"TR182|182T"}),  # the same family; the registers put the 182T there too
    ("CC19", "CNA182", TAKE_OFF, {"H": r"CC19.*"}),  # two seats, 1 040 kg, but over 5 dB from the CNA172
    ("COL3", "CNA182", TAKE_OFF, {"H": r"LC4[02].*"}),  # 1 540 kg
    ("COL4", "CNA182", TAKE_OFF, {"H": r"LC41.*"}),  # 1 630 kg
    ("DA50", "CNA182", TAKE_OFF, {"H": r"DA 50.*"}),  # 2 000 kg
    ("G120", "CNA182", TAKE_OFF, {"H": r"G 120A.*"}),  # 1 440 to 1 490 kg
    ("GA8", "CNA182", TAKE_OFF, {"H": r"GA8.*"}),  # high wing, 1 810 to 1 910 kg
    ("M20P", "CNA182", TAKE_OFF, {"H": r"M20[A-JLRS]"}),  # 1 110 to 1 530 kg
    ("M20T", "CNA182", TAKE_OFF, {"H": r"M20[KM].*"}),  # 1 320 to 1 530 kg
    ("P28B", "CNA182", TAKE_OFF, {"H": r"PA-28-(201T|235|236)"}),  # 1 320 to 1 360 kg
    ("P28S", "CNA182", TAKE_OFF, {"H": r"PA-28R-201T"}),  # 1 320 kg
    ("P28U", "CNA182", TAKE_OFF, {"H": r"PA-28RT-201T"}),  # 1 320 kg
    ("P32R", "CNA182", TAKE_OFF, {"H": r"PA-32R-.*"}),  # 1 630 kg
    ("PA24", "CNA182", TAKE_OFF, {"H": r"PA-24-.*"}),  # 1 270 to 1 450 kg
    ("PA32", "CNA182", TAKE_OFF, {"H": r"PA-32-.*"}),  # 1 540 to 1 630 kg
    ("PA46", "CNA182", TAKE_OFF, {"H": r"PA-46R?-3[15]0.*"}),  # 1 950 kg; no heavier one in the ANP
    ("S05R", "CNA182", TAKE_OFF, {"H": r"S205.*"}),  # 1 200 to 1 350 kg
    ("S22T", "CNA182", TAKE_OFF, {"H": r"SR22T"}),  # 1 540 to 1 630 kg
    ("SR20", "CNA182", TAKE_OFF, {"H": r"SR20"}),  # 1 320 to 1 430 kg
    ("SR22", "CNA182", TAKE_OFF, {"H": r"SR22"}),  # 1 540 to 1 630 kg
    ("T206", "CNA182", TAKE_OFF, {"H": r"T[UP]?206[A-H]?"}),  # same maker, 1 630 kg; the ANP's own cannot be used
    ("T210", "CNA182", TAKE_OFF, {"H": r"T210[A-R]?"}),  # same maker, 1 500 to 1 810 kg
    ("TAMP", "CNA182", TAKE_OFF, {"H": r"TB 9"}),  # 1 060 kg, but over 5 dB from the CNA172
    ("TB20", "CNA182", TAKE_OFF, {"H": r"TB 20"}),  # 1 340 to 1 400 kg
    ("TB21", "CNA182", TAKE_OFF, {"H": r"TB 21"}),  # 1 400 kg
    ("TOBA", "CNA182", TAKE_OFF, {"H": r"TB (10|200)"}),  # 1 150 kg, but over 5 dB from the CNA172
    ("WACF", "CNA182", TAKE_OFF, {"H": r"YMF.*"}),  # 1 260 to 1 340 kg
    ("Z26", "CNA182", TAKE_OFF, {"H": r"Z [1-5]26.*"}),  # 720 to 1 000 kg, but over 5 dB from the CNA172
    ("Z42", "CNA182", TAKE_OFF, {"H": r"Z 1?2?42.*"}),  # 920 to 1 090 kg, 180 to 210 hp; over 5 dB from the CNA172
    # The same, whose levels at take-off lack, or are not those of the common variants.
    ("AA1", "CNA182", OVERFLIGHT, {"H": r"AA-1.*"}),  # two seats, 680 to 730 kg; no overflight of the CNA172
    ("BE24", "CNA182", OVERFLIGHT, {"H": r"[ABC]24R"}),  # 1 250 kg
    ("BL17", "CNA182", OVERFLIGHT, {"H": r"17-30A"}),  # 1 450 to 1 510 kg
    ("BT36", "CNA182", OVERFLIGHT, {"H": r"[AB]36TC"}),  # 1 660 to 1 750 kg
    ("C206", "CNA182", OVERFLIGHT, {"H": r"[UP]?206[A-H]?"}),  # same maker, 1 630 kg; the ANP's own cannot be used
    ("C207", "CNA182", OVERFLIGHT, {"H": r"207A?"}),  # same maker, 1 720 kg
    ("C210", "CNA182", OVERFLIGHT, {"H": r"210[A-R]?"}),  # same maker, 1 320 to 1 750 kg; at take-off, the first alone
    ("C82R", "CNA182", OVERFLIGHT, {"H": r"F?R182"}),  # the same family, with a retractable gear
    ("F260", "CNA182", OVERFLIGHT, {"H": r"F260[CD]?"}),  # 1 000 to 1 100 kg, 260 hp
    ("M4", "CNA182", OVERFLIGHT, {"H": r"M-4-.*"}),  # high wing, 1 040 kg; no overflight of the CNA172
    ("P210", "CNA182", OVERFLIGHT, {"H": r"P210[NR]"}),  # same maker, 1 810 to 1 860 kg
    ("P28R", "CNA182", OVERFLIGHT, {"H": r"PA-28R-(180|200|201)"}),  # 1 140 to 1 250 kg; turbocharged alone at take-off
    ("P28T", "CNA182", OVERFLIGHT, {"H": r"PA-28RT-201"}),  # 1 250 kg; turbocharged alone at take-off
    ("P32T", "CNA182", OVERFLIGHT, {"H": r"PA-32RT-.*"}),  # 1 630 kg
    ("PA38", "CNA182", OVERFLIGHT, {"H": r"PA-38.*"}),  # two seats, 760 kg; no overflight of the CNA172
    ("PTS2", "CNA182", OVERFLIGHT, {"H": r"S-2.*"}),  # a biplane, 710 to 740 kg; no overflight of the CNA172
    ("PZ04", "CNA182", OVERFLIGHT, {"H": r"PZL-104 .*"}),  # high wing, 1 230 kg and more
    ("RF6", "CNA182", OVERFLIGHT, {"H": r"T67.*"}),  # two seats, 750 to 1 150 kg; no overflight of the CNA172
    ("SUBA", "CNA182", OVERFLIGHT, {"H": r"FA200.*"}),  # 1 060 to 1 150 kg; no overflight of the CNA172
    ("Z43", "CNA182", OVERFLIGHT, {"H": r"Z 43"}),  # 1 000 to 1 350 kg; no overflight of the CNA172
    # Two piston engines: the PA30, of 1 630 kg, or the BEC58P, of 2 770 kg. No level at take-off for their engines.
    ("BE76", "PA30", OVERFLIGHT, {"H": r"76"}),  # 1 770 kg
    ("BE95", "PA30", OVERFLIGHT, {"H": r"E?95"}),  # 1 810 to 1 910 kg
    ("GA7", "PA30", OVERFLIGHT, {"H": r"GA-7"}),  # 1 720 kg
    ("P68", "PA30", OVERFLIGHT, {"H": r"P\.68.*"}),  # 1 860 to 2 080 kg
    ("PA34", "PA30", OVERFLIGHT, {"H": r"PA-34.*"}),  # same maker, 1 810 to 2 160 kg
    ("PA44", "PA30", OVERFLIGHT, {"H": r"PA-44.*"}),  # same maker, 1 720 to 1 780 kg
    ("AEST", "BEC58P", OVERFLIGHT, {"H": r"PA-60.*"}),  # 2 590 to 2 860 kg
    ("BE55", "BEC58P", OVERFLIGHT, {"H": r"95-.?55.*|[DE]55"}),  # same maker, the same family, 2 210 to 2 400 kg
    ("BE58", "BEC58P", OVERFLIGHT, {"H": r"58"}),  # the same airframe, not pressurised
    ("BE60", "BEC58P", OVERFLIGHT, {"H": r"[AB]?60"}),  # same maker, 3 050 kg
    ("BN2P", "BEC58P", OVERFLIGHT, {"H": r"BN2[AB]?(-\d.*)?"}),  # 2 590 to 2 990 kg
    ("B58T", "BEC58P", TAKE_OFF, {"H": r"58PA?"}),  # the aircraft itself, all variants
    ("C303", "BEC58P", TAKE_OFF, {"H": r"T303"}),  # same maker, 2 340 kg
    ("C310", "BEC58P", OVERFLIGHT, {"H": r"T?310.*"}),  # 2 090 to 2 500 kg
    ("C337", "BEC58P", OVERFLIGHT, {"H": r"[FT]?337[A-H]?"}),  # an engine at each end; over 5 dB from the PA30
    ("C340", "BEC58P", OVERFLIGHT, {"H": r"340A?"}),  # 2 710 to 2 850 kg
    ("C402", "BEC58P", OVERFLIGHT, {"H": r"40[12][A-C]?"}),  # 2 860 to 3 110 kg
    ("C404", "BEC58P", OVERFLIGHT, {"H": r"404"}),  # 3 810 kg; no heavier ANP aircraft of its kind
    ("C414", "BEC58P", OVERFLIGHT, {"H": r"414A?"}),  # 2 880 to 3 130 kg
    ("C421", "BEC58P", OVERFLIGHT, {"H": r"421[A-C]?"}),  # 3 080 to 3 380 kg
    ("PA23", "BEC58P", OVERFLIGHT, {"H": r"PA-E?23-250"}),  # the Aztec, often filed there; the Apache has no level
    ("PA27", "BEC58P", OVERFLIGHT, {"H": r"PA-E?23-250"}),  # the Aztec, 2 270 to 2 360 kg
    ("DA42", "BEC58P", TAKE_OFF, {"H": r"DA 42.*"}),  # 1 700 to 1 900 kg; no level at take-off of the PA30
    # The full mass: without its modification, the DA62 is certified lighter than it is sold.
    ("DA62", "BEC58P", TAKE_OFF, {"H": r"DA 62", "J": r"MÄM 62-001( and OÄM 62-005)?"}),  # 2 300 kg
    ("P06T", "CNA172", TAKE_OFF, {"H": r"P2006.*"}),  # two engines of 100 hp for one of 160; 15 dB from the BEC58P
    ("P212", "BEC58P", TAKE_OFF, {"H": r"P2012.*"}),  # 3 600 kg
    ("P337", "BEC58P", OVERFLIGHT, {"H": r"P337.*"}),  # as the C337
    ("PA31", "BEC58P", OVERFLIGHT, {"H": r"PA-31(-3\d\d|P.*)?"}),  # some 3 000 kg; the ANP's own cannot be used
]
# Types that are an ANP aircraft themselves, under another name.
THEMSELVES = [
    ("B190", "1900D"),
    ("C208", "CNA208"),
    ("C25C", "CNA525C"),
    ("C441", "CNA441"),
    ("C55B", "CNA55B"),
    ("D228", "DO228"),
    ("PAY3", "PA42"),
]


def rows(path, sheet):
    """The texts of the cells of each row, by the letters of their columns."""
    with zipfile.ZipFile(path) as book:
        shared = ElementTree.fromstring(book.read("xl/sharedStrings.xml"))
        strings = ["".join(text.text or "" for text in entry.iter(MAIN + "t")) for entry in shared.iter(MAIN + "si")]
        for row in ElementTree.fromstring(book.read(f"xl/worksheets/{sheet}.xml")).iter(MAIN + "row"):
            cells = {}
            for cell in row:
                value = cell.findtext(MAIN + "v")
                if value is not None:
                    text = strings[int(value)] if cell.get("t") == "s" else value
                    cells[cell.get("r").rstrip("0123456789")] = text.strip()
            yield cells


def numbers(row, letters):
    """The numbers of these cells, or nothing if one lacks."""
    try:
        return [float(row[letter]) for letter in letters]
    except (KeyError, ValueError):
        return None


def levels(book, measure, cells):
    """For a departure and for an approach, the levels of each variant certified."""
    found = []
    for row in book:
        values = numbers(row, measure[1])
        if values is None or not all(re.fullmatch(text, row.get(letter, "")) for letter, text in cells.items()):
            continue
        if len(values) == 3:
            lateral, flyover, approach = values
            found.append(((lateral + flyover) / 2, approach))
        # A light aeroplane with a modification (column J) often has a quieter propeller, which few have: left aside, unless
        # it is asked for.
        elif ("J" in cells or not row.get("J")) and values[0] < LIMIT:
            found.append((values[0], values[0]))
    if not found:
        sys.exit(f"{cells}: no level")
    return found


def of_proxies(path):
    """The levels of the ANP aircraft, which the table of EASA holds through its corrections."""
    found = {}
    for row in rows(path, "sheet2"):
        values = numbers(row, ("N", "O", "P", "R", "S"))
        if values:
            lateral, flyover, approach, departure_db, approach_db = values
            pair = ((lateral + flyover) / 2 - departure_db, approach - approach_db)
            found.setdefault(row["Q"], []).append(pair)
    return {name: tuple(median(pair[i] for pair in pairs) for i in (0, 1)) for name, pairs in found.items()}


def main():
    folder, substitutions, output = map(Path, sys.argv[1:])
    books = {name: list(rows(folder / name, "sheet1")) for name in {name for name, _ in (JETS, HEAVY, TAKE_OFF)}}
    known = of_proxies(substitutions)
    for (name, measure), cells in PROXIES.items():
        found = levels(books[measure[0]], measure, cells)
        known[name, measure] = tuple(mean(level[i] for level in found) for i in (0, 1))
    table = [(code, proxy, "0.0", "0.0", 0) for code, proxy in THEMSELVES]
    for code, proxy, measure, cells in TYPES:
        found = levels(books[measure[0]], measure, cells)
        of_proxy = known.get((proxy, measure)) or known[proxy]
        # Adding zero makes a negative zero positive.
        corrections = [round(mean(level[i] for level in found) - of_proxy[i], 1) + 0.0 for i in (0, 1)]
        table.append((code, proxy, *(f"{value:.1f}" for value in corrections), len(found)))
    with open(output, "w", encoding="utf-8", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(("ICAO_CODE", "ANP_PROXY", "DELTA_DEP_dB", "DELTA_APP_dB", "VARIANTS"))
        writer.writerows(sorted(table))
    print(f"{output}: {len(table)} types")


main()
