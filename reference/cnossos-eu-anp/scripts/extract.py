#!/usr/bin/env python3
"""The extraction of the ANP data of the directive (the sheet `cnossos-eu-anp`, item 4).

Reads Tables I-1 to I-4 and I-6 to I-10 of Appendix I of Annex II of Directive (EU) 2015/996 and the points of
Delegated Directive (EU) 2021/1226 that amend them, from the two texts as the Publications Office publishes them in
PDF, and writes one CSV file a table, as amended, and the description of the extraction.

The words of each page and their boxes are those of poppler's `pdftotext -bbox-layout`. A cell is told by the place
of its words: the columns of a table are the spans that the words of its rows cover, which the script requires to be
as many as the table has columns. Whatever the script cannot be sure of stops it, saying where: a row read wrong is
the worst outcome.

Run once by the project, never by a user:

    python3 -I reference/cnossos-eu-anp/scripts/extract.py DIRECTIVE.pdf AMENDMENT.pdf reference/cnossos-eu-anp

Standard library only, and `pdftotext` (poppler) on the path.
"""

import argparse
import csv
import hashlib
import io
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field

SCRIPT_VERSION = 2

NS = "{http://www.w3.org/1999/xhtml}"
SOFT = "­"

DIRECTIVE = {"celex": "32015L0996", "pages": 823, "journal": "168", "first": 141, "last": 801}
AMENDMENT = {"celex": "32021L1226", "pages": 78, "journal": "269", "first": 40, "last": 78}

# The words of the marks of the Journal, along the top edge of a portrait page, the right edge of a landscape one.
MARK_WORDS = {"EN", "Official", "Journal", "of", "the", "European", "Union", "L"}
DATE = re.compile(r"\d{1,2}\.\d{1,2}\.\d{4}")
LANDSCAPE_MARGIN_X = 770.0
PORTRAIT_MARGIN_Y = 66.0
# Two words are on one line when their baselines differ by less than this, in points.
SAME_LINE = 2.5
# Two columns are apart when no word covers this much space between them, in points: the blank between the groups
# of thousands of a number is some 2 pt, between two columns 9 pt at the least.
COLUMN_GAP = 5.0


class Stop(Exception):
    """The extraction cannot be sure of what it reads."""


@dataclass
class Word:
    x0: float
    y0: float
    x1: float
    y1: float
    text: str


@dataclass
class Line:
    page: int
    y: float
    words: list

    def texts(self):
        return [w.text for w in self.words]

    def where(self):
        return f"page {self.page}, line at y {self.y:.1f} ({' '.join(self.texts())[:80]!r})"


# --- The grammars of the cells ---------------------------------------------------------------------------------------

IDENT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_\-/.+]*")
FLAP = re.compile(r"[A-Za-z0-9][A-Za-z0-9_\-/.+%]*( [A-Za-z0-9_\-/.+%]+)*")
INTEGER = re.compile(r"\d+")
# A number as the texts write it: a minus `–` (2015, often followed by a blank) or `-` (2021), digits grouped by
# thousands with blanks or not, a decimal comma, an exponent (2021).
NUMBER = re.compile(r"(?P<sign>– ?|-)?(?P<int>\d{1,3}(?: \d{3})+|\d+)(?:,(?P<frac>\d+))?(?:E(?P<exp>[-+]?\d+))?")


def plain_number(text):
    """The number of a cell in the notation of the files: the decimal point, no separator of thousands, the minus `-`,
    no exponent, the digits as written. The exponent is undone by moving the point in the text, never through a
    float. None when the text is not a number."""
    m = NUMBER.fullmatch(text)
    if not m:
        return None
    digits = m.group("int").replace(" ", "")
    frac = m.group("frac") or ""
    if m.group("exp") is not None:
        exp = int(m.group("exp"))
        all_digits = digits + frac
        point = len(digits) + exp
        if point <= 0:
            all_digits = "0" * (1 - point) + all_digits
            point = 1
        elif point > len(all_digits):
            all_digits = all_digits + "0" * (point - len(all_digits))
        digits, frac = all_digits[:point], all_digits[point:]
        digits = digits.lstrip("0") or "0"
    out = digits + ("." + frac if frac else "")
    return ("-" if m.group("sign") else "") + out


@dataclass
class Column:
    header: str
    grammar: str  # ident, flap, text, number, integer, stage, or a word set "a|b"
    required: bool = True


def col(header, grammar, required=True):
    return Column(header, grammar, required)


def check_cell(column, text, where):
    """The text of a cell as the file writes it, or Stop."""
    if text == "":
        if column.required:
            raise Stop(f"{where}: the column {column.header!r} is blank")
        return ""
    if SOFT in text:
        raise Stop(f"{where}: a soft hyphen left in {text!r}, column {column.header!r}")
    g = column.grammar
    if g == "number":
        value = plain_number(text)
        if value is None:
            raise Stop(f"{where}: {text!r} is not a number, column {column.header!r}")
        return value
    ok = {
        "ident": lambda t: IDENT.fullmatch(t),
        "flap": lambda t: FLAP.fullmatch(t),
        "text": lambda t: t.strip() == t and "  " not in t,
        "integer": lambda t: INTEGER.fullmatch(t),
        "stage": lambda t: INTEGER.fullmatch(t) or t == "M",
    }.get(g)
    if ok is None:
        ok = lambda t: t in g.split("|")  # noqa: E731
    if not ok(text):
        raise Stop(f"{where}: {text!r} does not fit the column {column.header!r} ({g})")
    return text


# --- The tables ----------------------------------------------------------------------------------------------------

STEP_TYPES = "Takeoff|Climb|Accelerate|Accelerate_Percent|Descend|Descend-Idle|Descend-Decel|Level|Level-Idle|Level-Decel|Land|Decelerate"
BANDS = [50, 63, 80, 100, 125, 160, 200, 250, 315, 400, 500, 630, 800, 1000, 1250, 1600, 2000, 2500, 3150, 4000,
         5000, 6300, 8000, 10000]
DISTANCES = [200, 400, 630, 1000, 2000, 4000, 6300, 10000, 16000, 25000]


@dataclass
class Table:
    name: str  # I-1
    file: str
    caption: str
    columns: list
    key: tuple  # the indices of the columns of the key
    first_header: str  # the text of the header of the first column, which a row never starts with

    def key_of(self, row):
        return tuple(row[i] for i in self.key)


TABLES = [
    Table("I-1", "I-1_aerodynamic_coefficients.csv", "Aerodynamic coefficients", [
        col("ACFT_ID", "ident"), col("OP_TYPE", "A|D"), col("FLAP_ID", "flap"),
        col("B (ft/lb)", "number", False), col("C (kt/√lb)", "number", False), col("D (kt/√lb)", "number", False),
        col("R", "number"),
    ], (0, 1, 2), "ACFT_ID"),
    Table("I-2", "I-2_aircraft.csv", "Aircrafts", [
        col("ACFTID", "ident"), col("Description", "text"), col("Engine Type", "Jet|Turboprop|Piston"),
        col("Numb of Engines", "integer"), col("Weight Class", "text"), col("Owner Category", "text"),
        col("MGTOW (lb)", "number"), col("MGLW (lb)", "number"), col("Max Landing Dist (ft)", "number"),
        col("Max Sea Level Static Thrust (lb)", "number"), col("Noise Chapter", "integer"), col("NPD_ID", "ident"),
        col("Power Parameter", "CNT (lb)|CNT (% of Max Static Thrust)|Other (RPM)"),
        col("Approach Spectral Class ID", "integer"), col("Departure Spectral Class ID", "integer"),
        col("Lateral Directivity Identifier", "Wing|Fuselage|Prop"),
    ], (0,), "ACFTID"),
    Table("I-3", "I-3_approach_steps.csv", "Default approach procedural steps", [
        col("ACFTID", "ident"), col("Profile_ID", "ident"), col("Step number", "integer"),
        col("Step type", STEP_TYPES), col("Flap_ID", "flap", False),
        col("Start Altitude (ft)", "number", False), col("Start CAS (kt)", "number", False),
        col("Descent Angle (deg)", "number", False), col("Touchdown Roll (ft)", "number", False),
        col("Distance (ft)", "number", False), col("Start Thrust (% Max thrust)", "number", False),
    ], (0, 1, 2), "ACFTID"),
    Table("I-4", "I-4_departure_steps.csv", "Default departures procedural steps", [
        col("ACFTID", "ident"), col("Profile_ID", "ident"), col("Stage Length", "stage"),
        col("Step Number", "integer"), col("Step Type", STEP_TYPES), col("Thrust Rating", "ident"),
        col("Flap_ID", "flap", False), col("End Point Altitude (ft)", "number", False),
        col("Rate Of Climb (ft/min)", "number", False), col("End Point CAS (kt)", "number", False),
        col("Accelerate_Percent (%)", "number", False),
    ], (0, 1, 2, 3), "ACFTID"),
    Table("I-6", "I-6_weights.csv", "Default weights", [
        col("ACFTID", "ident"), col("Stage Length", "stage"), col("Weight (lb)", "number"),
    ], (0, 1), "ACFTID"),
    Table("I-7", "I-7_jet_coefficients.csv", "Jet engine coefficients", [
        col("ACFTID", "ident"), col("Thrust rating", "ident"), col("E (lb)", "number"), col("F (lb/kt)", "number"),
        col("Ga (lb/ft)", "number"), col("Gb (lb/ft2)", "number"), col("H (lb/°C)", "number"),
        col("K1 (lb/EPR)", "number", False), col("K2 (lb/EPR2)", "number", False),
        col("K3 (lb/(N1/√θ))", "number", False), col("K4 (lb/(N1/√θ)2)", "number", False),
    ], (0, 1), "ACFTID"),
    Table("I-8", "I-8_propeller_coefficients.csv", "Propeller engine coefficients", [
        col("ACFT_ID", "ident"), col("Thrust rating", "ident"), col("Propeller Efficiency", "number"),
        col("Installed Net Propulsive Power (hp)", "number"),
    ], (0, 1), "ACFT_ID"),
    Table("I-9", "I-9_npd.csv", "Noise power distance data (NPD data)", [
        col("NPD_ID", "ident"), col("Noise metric", "LAmax|SEL"), col("Op type", "A|D"),
        col("Power setting (the ‘Power Parameter’ field in the ‘Aircraft’ table specifies the power setting type "
            "and unit)", "number"),
    ] + [col(f"L_{d}ft", "number") for d in DISTANCES], (0, 1, 2, 3), "NPD_ID"),
    Table("I-10", "I-10_spectral_classes.csv", "Spectral classes", [
        col("Spectral Class ID", "integer"), col("Op Type", "Departure|Approach"), col("Description", "text"),
    ] + [col(f"L_{b}Hz", "number", False) for b in BANDS], (0,), "Spectral"),
]
BY_NAME = {t.name: t for t in TABLES}
# The words of the header of the first column, which a row never starts with.
HEADER_FIRST_WORDS = {"ACFT_ID", "ACFTID", "NPD_ID", "Spectral", "Spec" + SOFT, "tral", "Class", "ID"}


# --- Reading the pages ---------------------------------------------------------------------------------------------

def sha256(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def poppler_version():
    out = subprocess.run(["pdftotext", "-v"], capture_output=True, text=True)
    m = re.search(r"pdftotext version (\S+)", out.stdout + out.stderr)
    if not m:
        raise Stop("cannot tell the version of pdftotext")
    return m.group(1)


def read_pages(pdf, text):
    """The body lines of the pages `first` to `last` of a text, the marks of the Journal checked and removed."""
    out = subprocess.run(
        ["pdftotext", "-bbox-layout", "-f", str(text["first"]), "-l", str(text["last"]), pdf, "-"],
        capture_output=True, check=True)
    root = ET.fromstring(out.stdout)
    lines = []
    for number, page in enumerate(root.iter(NS + "page"), text["first"]):
        width, height = float(page.get("width")), float(page.get("height"))
        landscape = width > height
        words = [Word(float(w.get("xMin")), float(w.get("yMin")), float(w.get("xMax")), float(w.get("yMax")),
                      w.text or "") for w in page.iter(NS + "word")]
        body, marks = [], []
        for w in words:
            in_margin = w.x0 >= LANDSCAPE_MARGIN_X if landscape else w.y1 <= PORTRAIT_MARGIN_Y
            (marks if in_margin else body).append(w)
        check_marks(number, marks, text)
        lines.extend(group_lines(number, body))
    if number != text["last"]:
        raise Stop(f"pdftotext gave pages up to {number}, where {text['last']} was asked")
    return lines


def check_marks(number, marks, text):
    """The margin of a page holds the marks of the Journal and nothing else, its page number the page's."""
    seen = set()
    for w in marks:
        if w.text in MARK_WORDS or DATE.fullmatch(w.text):
            seen.add("date" if DATE.fullmatch(w.text) else w.text)
        elif w.text == f"{text['journal']}/{number + offset(text)}":
            seen.add("page")
        else:
            raise Stop(f"page {number}: {w.text!r} in the margin, which is not a mark of the Journal")
    if seen != MARK_WORDS | {"date", "page"}:
        raise Stop(f"page {number}: the marks of the Journal are incomplete ({sorted(seen)})")


def offset(text):
    """The page of the Journal is the page of the file plus this."""
    return 0 if text["journal"] == "168" else 64


def group_lines(number, words):
    words = sorted(words, key=lambda w: (w.y1, w.x0))
    lines = []
    for w in words:
        if lines and w.y1 - lines[-1].y < SAME_LINE:
            lines[-1].words.append(w)
        else:
            lines.append(Line(number, w.y1, [w]))
    for line in lines:
        line.words.sort(key=lambda w: w.x0)
    return lines


# --- Cutting the lines into cells ----------------------------------------------------------------------------------

def spans(lines, where):
    """The spans of the columns: the union of the boxes of the words of the lines, left to right."""
    boxes = sorted((w.x0, w.x1) for line in lines for w in line.words)
    out = []
    for x0, x1 in boxes:
        if out and x0 < out[-1][1] + COLUMN_GAP:
            out[-1][1] = max(out[-1][1], x1)
        else:
            out.append([x0, x1])
    if not out:
        raise Stop(f"{where}: no row")
    return out


def column_of(word, cols):
    for i, (x0, x1) in enumerate(cols):
        if x0 <= word.x0 and word.x1 <= x1:
            return i
    raise Stop(f"the word {word.text!r} is in no column")  # the spans cover every word: never


def join(previous, piece):
    """A cell continued on the next line: a soft hyphen undone, a word cut after a hyphen, a slash or an underscore
    joined (`Accelerate_` / `Percent`), and the names of the spectral classes, which hold no blank (`2-Engine.` /
    `HighByPass.Tfan`, `4-Engine.Tfan` / `+Supersonic`); else a blank."""
    if previous.endswith(SOFT):
        return previous[:-1] + piece
    if previous.endswith(("-", "/", "_", ".")) or piece.startswith("+"):
        return previous + piece
    return previous + " " + piece


def placed(cols, reference, where):
    """The column of each span of words: its own place when there are as many spans as columns; else, where a
    column is blank on every row, the one span of `reference` (the spans of the same table where every column is
    filled) that it overlaps, each at most once."""
    if reference is None or len(cols) == len(reference):
        return list(range(len(cols)))
    out = []
    for a, b in cols:
        hits = [i for i, (c, d) in enumerate(reference) if a < d and c < b]
        if len(hits) != 1 or (out and hits[0] <= out[-1]):
            raise Stop(f"{where}: the span {a:.0f}-{b:.0f} of the words is not one column of the reference "
                       f"({' '.join(f'{c:.0f}-{d:.0f}' for c, d in reference)})")
        out.append(hits[0])
    return out


def rows_of(lines, columns, n, where, reference=None):
    """The rows of body lines, whose words fill `n` columns (the first `n` of the table): a row begins with a word
    in the first column, but where the first column of the row above ends with a hyphen; a line without one
    continues the row above. A column blank on every row is placed by `reference`."""
    cols = spans(lines, where)
    if len(cols) != n and (reference is None or len(reference) != n or len(cols) > n):
        raise Stop(f"{where}: the words make {len(cols)} columns, where {n} are expected "
                   f"({' '.join(f'{a:.0f}-{b:.0f}' for a, b in cols)})")
    index = placed(cols, reference, where)
    rows = []
    for line in lines:
        cells = [[] for _ in range(n)]
        for w in line.words:
            cells[index[column_of(w, cols)]].append(w.text)
        texts = [" ".join(c) for c in cells]
        starts = bool(texts[0]) and not (rows and rows[-1][0][0].endswith(("-", SOFT)))
        if starts:
            rows.append(([t for t in texts], line))
        else:
            if not rows:
                raise Stop(f"{line.where()}: a line that continues no row")
            row = rows[-1][0]
            for i, t in enumerate(texts):
                if t:
                    row[i] = join(row[i], t) if row[i] else t
    return rows


# A flap setting that the text typesets as a number with a blank of thousands (`1 500`, the departure steps of the
# A300-622R and the A310-304), where Table I-1 writes it `1500`.
THOUSANDS = re.compile(r"\d{1,3}(?: \d{3})+")
FLAPS_AS_NUMBERS = {}  # the table -> the flap settings written without the blank


def checked(table, raw_rows, n):
    """The rows, each cell checked by its column, the columns past `n` blank."""
    out = []
    for texts, line in raw_rows:
        for i in range(n):
            if table.columns[i].grammar == "flap" and THOUSANDS.fullmatch(texts[i]):
                texts[i] = texts[i].replace(" ", "")
                FLAPS_AS_NUMBERS[table.name] = FLAPS_AS_NUMBERS.get(table.name, 0) + 1
        cells = [check_cell(table.columns[i], texts[i], line.where()) for i in range(n)]
        for i in range(n, len(table.columns)):
            cells.append(check_cell(table.columns[i], "", line.where()))
        out.append((cells, line))
    return out


# --- The directive of 2015 -----------------------------------------------------------------------------------------

TITLE = re.compile(r"Table (I-\d+)(?: \(part (\d)\))?")


def segments(lines):
    """The lines of each table of the directive, from its title to the next: (name, part, lines)."""
    out = []
    for line in lines:
        m = TITLE.fullmatch(" ".join(line.texts()))
        if m:
            out.append([m.group(1), int(m.group(2) or 0), []])
        elif out:
            out[-1][2].append(line)
    return out


def is_row_start(line, table, left):
    first = line.words[0]
    return (first.x0 < left + 15 and first.text not in HEADER_FIRST_WORDS
            and check_first(table, first.text))


def check_first(table, text):
    """Whether a word may begin a row: the first cell, or its first piece when it is cut by a hyphen."""
    if text.endswith(SOFT):
        text = text[:-1]
    g = table.columns[0].grammar
    return bool(IDENT.fullmatch(text)) if g == "ident" else bool(INTEGER.fullmatch(text))


def table_2015(name, part, lines, caption_expected):
    """The layouts of one table of 2015 (its pages with one header), each with its rows."""
    table = BY_NAME[name]
    by_page = {}
    for line in lines:
        by_page.setdefault(line.page, []).append(line)
    layouts = []  # [header, [body lines], pages]
    for k, (page, page_lines) in enumerate(sorted(by_page.items())):
        left = min(line.words[0].x0 for line in page_lines)
        start = next((i for i, line in enumerate(page_lines) if is_row_start(line, table, left)), None)
        if start is None:
            raise Stop(f"Table {name}, page {page}: no row")
        header = [" ".join(line.texts()) for line in page_lines[:start]]
        if k == 0:
            if not header or header[0] != caption_expected:
                raise Stop(f"Table {name}, page {page}: the caption is {header[:1]}, where {caption_expected!r}")
            header = header[1:]
        if not layouts or layouts[-1][0] != header:
            layouts.append([header, [], []])
        layouts[-1][1].extend(page_lines[start:])
        layouts[-1][2].append(page)
    return layouts


def header_letters(header_lines):
    return sorted("".join(header_lines).replace(" ", "").replace(SOFT, ""))


def check_header(table, header_lines, n, where):
    """The header of a page holds the words of the headers of the columns, and nothing else (their letters compared,
    the blanks and the soft hyphens aside)."""
    expected = sorted("".join(c.header for c in table.columns[:n]).replace(" ", ""))
    if header_letters(header_lines) != expected:
        raise Stop(f"{where}: the header {header_lines} is not that of the columns {[c.header for c in table.columns[:n]]}")


def read_2015(pdf):
    lines = read_pages(pdf, DIRECTIVE)
    tables = {}  # name -> list of (part, rows)
    partial_10 = None
    references = {}  # name -> the spans of a part of the table whose every column is filled
    for name, part, seg_lines in segments(lines):
        if name == "I-5":
            continue
        if name not in BY_NAME:
            raise Stop(f"a table {name} among the pages read")
        table = BY_NAME[name]
        caption = table.caption
        layouts = table_2015(name, part, seg_lines, caption)
        where = f"Table {name}" + (f" (part {part})" if part else "")
        if name == "I-10":
            if len(layouts) != 2:
                raise Stop(f"{where}: {len(layouts)} printings, where 2 (11 bands, then 24)")
            (h11, body11, pages11), (h24, body24, pages24) = layouts
            check_header(table, h11, 14, f"{where}, pages {pages11}")
            check_header(table, h24, 27, f"{where}, pages {pages24}")
            partial_10 = checked(table, rows_of(body11, table.columns, 14, where + " (11 bands)"), 14)
            rows = checked(table, rows_of(body24, table.columns, 27, where + " (24 bands)"), 27)
        else:
            if len(layouts) != 1:
                raise Stop(f"{where}: the header changes from page to page ({[p for _, _, p in layouts]})")
            header, body, pages = layouts[0]
            n = len(table.columns)
            check_header(table, header, n, f"{where}, pages {pages[0]} to {pages[-1]}")
            cols = spans(body, where)
            if len(cols) == n:
                references.setdefault(name, cols)
            rows = checked(table, rows_of(body, table.columns, n, where, references.get(name)), n)
        tables.setdefault(name, []).append((part, [cells for cells, _ in rows]))
    return tables, [cells for cells, _ in partial_10]


# --- The amendment of 2021 -----------------------------------------------------------------------------------------

def blocks_2021(lines):
    """The point (21) of the amendment: its instructions, in order, and the quoted blocks between them."""
    start = next((i for i, line in enumerate(lines)
                  if " ".join(line.texts()) == "(21) Appendix I is amended as follows:"), None)
    if start is None:
        raise Stop("the amendment: no point (21) 'Appendix I is amended as follows:'")
    items = []  # ("text", [lines]) or ("block", [lines])
    inside = False
    for line in lines[start + 1:]:
        words = [Word(w.x0, w.y0, w.x1, w.y1, w.text) for w in line.words]
        out_words = []
        for at, w in enumerate(words):
            # A quoted block begins a line; a quote inside a sentence names a word (‘Spectral Class ID’).
            if not inside and at == 0 and w.text.startswith("‘"):
                inside = True
                items.append(("block", []))
                w.text = w.text[1:]
                if not w.text:
                    continue
            if inside:
                end = re.search(r"’[;.:]?$", w.text)
                if end:
                    w.text = w.text[:end.start()]
                    if w.text:
                        out_words.append(w)
                    if out_words:
                        items[-1][1].append(Line(line.page, line.y, out_words))
                    out_words = []
                    inside = False
                    continue
                out_words.append(w)
            else:
                out_words.append(w)
        if out_words:
            if inside:
                items[-1][1].append(Line(line.page, line.y, out_words))
            else:
                if not (items and items[-1][0] == "text"):
                    items.append(("text", []))
                items[-1][1].append(Line(line.page, line.y, out_words))
    if inside:
        raise Stop("the amendment: a quote never closed")
    return items


# The points of (21), in order: the instruction before each block, what the block is, its table, and how many of
# the first columns of the table its words fill (those after are blank on every row of the block: the coefficients K
# of the jets of point (j), the share of an acceleration of the steps of the 737MAX8 in point (f)).
POINTS = [
    (r"\(a\) the title of the appendix is replaced by the following:", "title", None, None),
    (r"\(b\) in Table I-1, the rows starting with the row", "named", "I-1", None),
    (r"up to the last row of the table are replaced by the following:", "replace_to_end", "I-1", 7),
    (r"\(c\) in Table I-2, the rows corresponding to the AIRCFTID 737700 and 737800 are correspondingly replaced by:",
     "replace", "I-2", 16),
    (r"\(d\) in Table I-2, the following rows are added:", "add", "I-2", 16),
    (r"\(e\) in Table I-3, the following rows are added:", "add", "I-3", 11),
    (r"\(f\) in Table I-4 \(part 1\), the following rows are added:", "add1", "I-4", 10),
    (r"\(g\) in Table I-4 \(part 2\), the following rows are added:", "add2", "I-4", 11),
    (r"\(h\) in Table I-4 \(part 3\), the following rows are added:", "add3", "I-4", 11),
    (r"\(i\) in Table I-6, the following rows are added:", "add", "I-6", 3),
    (r"\(j\) in Table I-7, after the row", "named", "I-7", None),
    (r"the following rows are added:", "insert_after", "I-7", 7),
    (r"\(k\) in Table I-9, the following rows are added:", "add", "I-9", 14),
    (r"\(l\) in Table I-10, the following rows are inserted after the row corresponding to ‘Spectral Class ID’ "
     r"number 138:", "insert_after_138", "I-10", 14),
    (r"\(m\) in Table I-10, the following rows are added:", "add", "I-10", 14),
]


def read_2021(pdf):
    lines = read_pages(pdf, AMENDMENT)
    items = blocks_2021(lines)
    # The instructions and the blocks alternate; the text after the last block ends the point.
    pairs = []
    i = 0
    for pattern, kind, name, n in POINTS:
        if i + 1 >= len(items) or items[i][0] != "text" or items[i + 1][0] != "block":
            raise Stop(f"the amendment: the point {pattern!r} is not followed by a quoted block")
        # The lines of the text before the instruction continue the block before it: a cell of its last row
        # written below the line that closed the quote (the description of the 737800 in point (c)).
        text_lines = items[i][1]
        for k in range(len(text_lines)):
            text = " ".join(w.text for line in text_lines[k:] for w in line.words).strip().lstrip(";").strip()
            if re.fullmatch(pattern, text):
                break
        else:
            text = " ".join(w.text for line in text_lines for w in line.words)
            raise Stop(f"the amendment: {text!r} where the point {pattern!r} is expected")
        if k:
            if not pairs:
                raise Stop(f"the amendment: {text_lines[0].where()} before the first point")
            pairs[-1][3].extend(text_lines[:k])
        pairs.append((kind, name, n, items[i + 1][1]))
        i += 2
    rest = " ".join(w.text for k, ls in items[i:] if k == "text" for line in ls for w in line.words).strip()
    if any(k == "block" for k, _ in items[i:]) or not re.match(r"^;?\s*(Article 2|$)", rest):
        raise Stop(f"the amendment: after the point (m), {rest[:80]!r}")
    out = []
    for kind, name, n, block in pairs:
        where = f"the amendment, {kind} of Table {name}" if name else "the amendment, its title"
        if kind == "title":
            text = " ".join(w.text for line in block for w in line.words)
            if not text.startswith("Appendix I:"):
                raise Stop(f"{where}: {text!r}")
            continue
        table = BY_NAME[name]
        if kind == "named":
            if len(block) != 1:
                raise Stop(f"{where}: the named row is {len(block)} lines")
            out.append((kind, name, block[0].texts()))
            continue
        rows = checked(table, rows_of(block, table.columns, n, where), n)
        out.append((kind, name, [cells for cells, _ in rows]))
    return out


# --- The amended tables --------------------------------------------------------------------------------------------

@dataclass
class Counts:
    read_2015: dict = field(default_factory=dict)
    replaced: int = 0
    added: int = 0
    inserted: int = 0
    renamed: int = 0
    twice: list = field(default_factory=list)
    kept: int = 0
    notes: list = field(default_factory=list)


def named_key(table, words):
    """The key of a row that the amendment names, from its words in order: the cells of its key are filled and
    hold no blank."""
    return tuple(words[i] for i in table.key), words


def amend(tables_2015, amendment):
    counts = {name: Counts() for name in BY_NAME}
    parts = {name: [rows for _, rows in tables_2015[name]] for name in BY_NAME}
    for name in BY_NAME:
        counts[name].read_2015 = {(p or 1): len(rows) for p, rows in tables_2015[name]}
    origin = {}  # id(row) -> "2021"
    pending_named = None
    for kind, name, payload in amendment:
        table = BY_NAME[name]
        c = counts[name]
        if kind == "named":
            pending_named = payload
            continue
        for row in payload:
            origin[id(row)] = "2021"
        rows = parts[name]
        if kind == "replace_to_end":
            key, words = named_key(table, pending_named)
            body = rows[-1]
            at = next((i for i, r in enumerate(body) if table.key_of(r) == key), None)
            if at is None:
                raise Stop(f"Table {name}: the named row {key} is not in the text of 2015")
            named = [plain_number(t) or t for t in words]
            if named != body[at]:
                c.notes.append(f"the row named by the amendment, {' '.join(words)}, is in the text of 2015 as "
                               f"{' '.join(v if v else '(blank)' for v in body[at])}")
            c.replaced += len(body) - at
            del body[at:]
            body.extend(payload)
            c.added += len(payload)
        elif kind == "replace":
            body = rows[0]
            for row in payload:
                at = [i for i, r in enumerate(body) if table.key_of(r) == table.key_of(row)]
                if len(at) != 1:
                    raise Stop(f"Table {name}: the row {table.key_of(row)} to replace is {len(at)} times in 2015")
                body[at[0]] = row
                c.replaced += 1
            c.notes.append(f"{len(payload)} rows replaced in place")
        elif kind in ("add", "add1", "add2", "add3"):
            index = {"add": len(rows) - 1, "add1": 0, "add2": 1, "add3": 2}[kind]
            rows[index].extend(payload)
            c.added += len(payload)
        elif kind in ("insert_after", "insert_after_138"):
            body = rows[0]
            if kind == "insert_after":
                key, _ = named_key(table, pending_named)
            else:
                key = ("138",)
            at = [i for i, r in enumerate(body) if table.key_of(r) == key]
            if len(at) != 1:
                raise Stop(f"Table {name}: the row {key} to insert after is {len(at)} times in 2015")
            body[at[0] + 1:at[0] + 1] = payload
            c.inserted += len(payload)
        else:
            raise Stop(kind)
    # Q15: the 737 MAX 8, `737MAX8` in the steps the amendment adds, `7378MAX` in Table I-2.
    for name in BY_NAME:
        for rows in parts[name]:
            for row in rows:
                if row[0] == "737MAX8":
                    if origin.get(id(row)) != "2021" or name not in ("I-3", "I-4"):
                        raise Stop(f"Table {name}: 737MAX8 in a row the amendment does not add")
                    row[0] = "7378MAX"
                    counts[name].renamed += 1
    final = {}
    for name, table in BY_NAME.items():
        rows = [row for part in parts[name] for row in part]
        last = {}
        for i, row in enumerate(rows):
            last[table.key_of(row)] = i
        kept = []
        for i, row in enumerate(rows):
            if last[table.key_of(row)] != i:
                counts[name].twice.append(list(table.key_of(row)))
            else:
                kept.append(row)
        counts[name].kept = len(kept)
        final[name] = kept
    return final, counts


def check_partial(full, partial):
    """The printing of Table I-10 with 11 bands agrees with the one with 24, cell for cell."""
    by_id = {row[0]: row for row in full}
    compared = 0
    for row in partial:
        other = by_id.get(row[0])
        if other is None:
            raise Stop(f"Table I-10: the class {row[0]} of the printing with 11 bands is not in the one with 24")
        for i in range(14):
            if row[i] != other[i]:
                raise Stop(f"Table I-10: the class {row[0]}, column {BY_NAME['I-10'].columns[i].header!r}: "
                           f"{row[i]!r} with 11 bands, {other[i]!r} with 24")
            compared += 1
    if len(partial) != len(full):
        raise Stop(f"Table I-10: {len(partial)} classes with 11 bands, {len(full)} with 24")
    return compared


# --- Writing -------------------------------------------------------------------------------------------------------

def csv_bytes(table, rows):
    buffer = io.StringIO(newline="")
    writer = csv.writer(buffer, lineterminator="\n")
    writer.writerow([c.header for c in table.columns])
    writer.writerows(rows)
    return buffer.getvalue().encode("utf-8")


def toml_string(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def description(texts, files, counts, compared_10, blank_classes, script_sha):
    out = []
    w = out.append
    w("# The extraction of the ANP data of Directive (EU) 2015/996, Annex II, Appendix I, as amended by Delegated")
    w("# Directive (EU) 2021/1226 (the sheet `cnossos-eu-anp`, item 4). Written by scripts/extract.py; do not edit.")
    w("")
    choices = [
        "Tables I-1 to I-4 and I-6 to I-10, as amended in 2021, every amendment applied as the text writes it.",
        "Table I-5, Default fixed points profiles, holds a copy of the rows of Table I-2 and no profile: not extracted.",
        "Of a key held twice in a table as amended, the later row is kept and the earlier left out (each below).",
        "The 737 MAX 8 is written 7378MAX, the identifier of Table I-2, where the amendment writes 737MAX8 in the "
        "rows it adds to Tables I-3 and I-4 (part 1): those of Table I-3 are, value for value, the approach steps "
        "of 7378MAX in the release 2.3 of EASA.",
        "Table I-10 is printed twice in 2015, with the 11 bands of 50 Hz to 500 Hz, then with the 24 of 50 Hz to "
        "10 kHz: the full printing is read, and the partial one is checked against it, cell for cell.",
        "The four classes that the amendment adds to Table I-10 have the 11 bands of 50 Hz to 500 Hz only: the 13 "
        "others are written blank.",
        "A flap setting that the text typesets as a number with a blank of thousands (1 500, in the departure steps "
        "of the A300-622R and the A310-304) is written without it (1500), as Table I-1 writes it.",
        "A number is written with a decimal point, without a separator of thousands, with the minus -, and an "
        "exponent of the text written out in plain decimals; a blank cell is empty.",
    ]
    w("choices = [")
    for c in choices:
        w(f"  {toml_string(c)},")
    w("]")
    w("")
    w("[extraction]")
    w(f"script = {toml_string('scripts/extract.py')}")
    w(f"script_version = {SCRIPT_VERSION}")
    w(f"script_sha256 = {toml_string(script_sha)}")
    w(f"pdftotext = {toml_string(texts['poppler'])}")
    w("")
    here = os.path.dirname(os.path.abspath(__file__))
    with open(os.path.join(here, "requirements.txt"), encoding="utf-8") as f:
        requirements = [line.strip() for line in f if line.strip()]
    w("[checker]")
    w(f"script = {toml_string('scripts/check.py')}")
    w(f"script_sha256 = {toml_string(sha256(os.path.join(here, 'check.py')))}")
    w("requirements = [" + ", ".join(toml_string(r) for r in requirements) + "]")
    w("")
    for t in texts["texts"]:
        w("[[texts]]")
        for k in ("role", "celex", "name", "sha256"):
            w(f"{k} = {toml_string(t[k])}")
        w(f"pages = {t['pages']}")
        w("")
    for celex, what in [("32015L0996R(01)", "corrects §2.1 to §2.5 and Appendix G of the directive, nothing of Appendix I"),
                        ("32015L0996R(02)", "corrects the Danish text only")]:
        w("[[corrigenda]]")
        w(f"celex = {toml_string(celex)}")
        w(f"corrects = {toml_string(what)}")
        w("")
    w("[table_i10]")
    w(f"cells_compared_between_the_two_printings = {compared_10}")
    w(f"classes_with_11_bands = [{', '.join(toml_string(c) for c in blank_classes)}]")
    w("")
    for name, table in BY_NAME.items():
        c = counts[name]
        f = files[name]
        w("[[files]]")
        w(f"table = {toml_string(name)}")
        w(f"name = {toml_string(table.file)}")
        w(f"sha256 = {toml_string(f['sha256'])}")
        w(f"rows = {c.kept}")
        for part, n in sorted(c.read_2015.items()):
            label = f"rows_2015_part_{part}" if name == "I-4" else "rows_2015"
            w(f"{label} = {n}")
        w(f"rows_replaced_2021 = {c.replaced}")
        w(f"rows_added_2021 = {c.added}")
        w(f"rows_inserted_2021 = {c.inserted}")
        w(f"rows_renamed_737MAX8 = {c.renamed}")
        w(f"flap_settings_typeset_as_numbers = {FLAPS_AS_NUMBERS.get(name, 0)}")
        w(f"keys_held_twice = {len(c.twice)}")
        w("keys_left_out = [" + ", ".join("[" + ", ".join(toml_string(k) for k in key) + "]" for key in c.twice) + "]")
        w("notes = [" + ", ".join(toml_string(n) for n in c.notes) + "]")
        w("")
    return "\n".join(out).encode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("directive", help="CELEX_32015L0996_EN.pdf")
    parser.add_argument("amendment", help="CELEX_32021L1226_EN.pdf")
    parser.add_argument("out", help="the folder of the extraction")
    args = parser.parse_args()
    try:
        texts = {"poppler": poppler_version(), "texts": [
            {"role": "the directive", "celex": DIRECTIVE["celex"], "name": "CELEX_32015L0996_EN.pdf",
             "sha256": sha256(args.directive), "pages": DIRECTIVE["pages"]},
            {"role": "the amendment", "celex": AMENDMENT["celex"], "name": "CELEX_32021L1226_EN.pdf",
             "sha256": sha256(args.amendment), "pages": AMENDMENT["pages"]},
        ]}
        tables_2015, partial_10 = read_2015(args.directive)
        compared = check_partial([r for _, rows in tables_2015["I-10"] for r in rows], partial_10)
        amendment = read_2021(args.amendment)
        final, counts = amend(tables_2015, amendment)
        blank_classes = [row[0] for row in final["I-10"] if any(v == "" for v in row[3:])]
        files = {}
        for name, table in BY_NAME.items():
            data = csv_bytes(table, final[name])
            files[name] = {"bytes": data, "sha256": hashlib.sha256(data).hexdigest()}
        desc = description(texts, files, counts, compared, blank_classes, sha256(__file__))
    except Stop as stop:
        print(f"extract.py: stopped: {stop}", file=sys.stderr)
        return 1
    for name, table in BY_NAME.items():
        with open(os.path.join(args.out, table.file), "wb") as f:
            f.write(files[name]["bytes"])
    with open(os.path.join(args.out, "description.toml"), "wb") as f:
        f.write(desc)
    total = sum(c.kept for c in counts.values())
    print(f"extract.py: {len(BY_NAME)} tables, {total} rows written to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
