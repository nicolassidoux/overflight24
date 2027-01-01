#!/usr/bin/env python3
"""The independent checker of the extraction of the ANP data of the directive (the sheet `cnossos-eu-anp`, item 11).

Reads the two texts again, with another engine than the extraction (pdfminer.six, which places each glyph), and its
own reading of the tables: it finds the tables and the points of the amendment, cuts the lines into cells, applies the
amendments and the choices that the description states, and compares every cell of every file and every count of the
description with what it read. It shares no code with `extract.py`.

    python -I reference/cnossos-eu-anp/scripts/check.py DIRECTIVE.pdf AMENDMENT.pdf reference/cnossos-eu-anp

in a virtual environment holding `requirements.txt`. Prints one line a table, then a closing line; a difference is a
failure (exit code 1).
"""

import csv
import hashlib
import os
import re
import sys
import tomllib

from pdfminer.high_level import extract_pages
from pdfminer.layout import LTChar, LTContainer

SHY = "­"

# The columns of each table, as the files name them, and the columns of the key (the sheet `cnossos-eu-anp`, item 4).
STEPS = ["Takeoff", "Climb", "Accelerate", "Accelerate_Percent", "Descend", "Descend-Idle", "Descend-Decel", "Level",
         "Level-Idle", "Level-Decel", "Land", "Decelerate"]
HZ = ["50", "63", "80", "100", "125", "160", "200", "250", "315", "400", "500", "630", "800", "1000", "1250", "1600",
      "2000", "2500", "3150", "4000", "5000", "6300", "8000", "10000"]
FT = ["200", "400", "630", "1000", "2000", "4000", "6300", "10000", "16000", "25000"]

# name: (file, caption, columns [(header, kind)], key, the word of the header of the first column)
# kind: "n" a number, "n?" a number or blank, "s" a text, "s?" a text or blank
SPEC = {
    "I-1": ("I-1_aerodynamic_coefficients.csv", "Aerodynamic coefficients",
            [("ACFT_ID", "s"), ("OP_TYPE", "s"), ("FLAP_ID", "s"), ("B (ft/lb)", "n?"), ("C (kt/√lb)", "n?"),
             ("D (kt/√lb)", "n?"), ("R", "n")], [0, 1, 2], "ACFT_ID"),
    "I-2": ("I-2_aircraft.csv", "Aircrafts",
            [("ACFTID", "s"), ("Description", "s"), ("Engine Type", "s"), ("Numb of Engines", "s"),
             ("Weight Class", "s"), ("Owner Category", "s"), ("MGTOW (lb)", "n"), ("MGLW (lb)", "n"),
             ("Max Landing Dist (ft)", "n"), ("Max Sea Level Static Thrust (lb)", "n"), ("Noise Chapter", "s"),
             ("NPD_ID", "s"), ("Power Parameter", "s"), ("Approach Spectral Class ID", "s"),
             ("Departure Spectral Class ID", "s"), ("Lateral Directivity Identifier", "s")], [0], "ACFTID"),
    "I-3": ("I-3_approach_steps.csv", "Default approach procedural steps",
            [("ACFTID", "s"), ("Profile_ID", "s"), ("Step number", "s"), ("Step type", "s"), ("Flap_ID", "s?"),
             ("Start Altitude (ft)", "n?"), ("Start CAS (kt)", "n?"), ("Descent Angle (deg)", "n?"),
             ("Touchdown Roll (ft)", "n?"), ("Distance (ft)", "n?"), ("Start Thrust (% Max thrust)", "n?")],
            [0, 1, 2], "ACFTID"),
    "I-4": ("I-4_departure_steps.csv", "Default departures procedural steps",
            [("ACFTID", "s"), ("Profile_ID", "s"), ("Stage Length", "s"), ("Step Number", "s"), ("Step Type", "s"),
             ("Thrust Rating", "s"), ("Flap_ID", "s?"), ("End Point Altitude (ft)", "n?"),
             ("Rate Of Climb (ft/min)", "n?"), ("End Point CAS (kt)", "n?"), ("Accelerate_Percent (%)", "n?")],
            [0, 1, 2, 3], "ACFTID"),
    "I-6": ("I-6_weights.csv", "Default weights", [("ACFTID", "s"), ("Stage Length", "s"), ("Weight (lb)", "n")],
            [0, 1], "ACFTID"),
    "I-7": ("I-7_jet_coefficients.csv", "Jet engine coefficients",
            [("ACFTID", "s"), ("Thrust rating", "s"), ("E (lb)", "n"), ("F (lb/kt)", "n"), ("Ga (lb/ft)", "n"),
             ("Gb (lb/ft2)", "n"), ("H (lb/°C)", "n"), ("K1 (lb/EPR)", "n?"), ("K2 (lb/EPR2)", "n?"),
             ("K3 (lb/(N1/√θ))", "n?"), ("K4 (lb/(N1/√θ)2)", "n?")], [0, 1], "ACFTID"),
    "I-8": ("I-8_propeller_coefficients.csv", "Propeller engine coefficients",
            [("ACFT_ID", "s"), ("Thrust rating", "s"), ("Propeller Efficiency", "n"),
             ("Installed Net Propulsive Power (hp)", "n")], [0, 1], "ACFT_ID"),
    "I-9": ("I-9_npd.csv", "Noise power distance data (NPD data)",
            [("NPD_ID", "s"), ("Noise metric", "s"), ("Op type", "s"),
             ("Power setting (the ‘Power Parameter’ field in the ‘Aircraft’ table specifies the power setting type "
              "and unit)", "n")] + [(f"L_{d}ft", "n") for d in FT], [0, 1, 2, 3], "NPD_ID"),
    "I-10": ("I-10_spectral_classes.csv", "Spectral classes",
             [("Spectral Class ID", "s"), ("Op Type", "s"), ("Description", "s")] + [(f"L_{h}Hz", "n?") for h in HZ],
             [0], "Spectral"),
}


class Failed(Exception):
    pass


# --- Glyphs, words, lines ------------------------------------------------------------------------------------------

def glyphs(container):
    for item in container:
        if isinstance(item, LTChar):
            yield item
        elif isinstance(item, LTContainer):
            yield from glyphs(item)


class Page:
    def __init__(self, number, width, height, lines):
        self.number, self.width, self.height, self.lines = number, width, height, lines


def read_text(pdf, first, last, journal, shift):
    """Each page: its lines from the top, each a list of words (x0, x1, text), the marks of the Journal removed."""
    pages = []
    for number, layout in zip(range(first, last + 1),
                              extract_pages(pdf, page_numbers=list(range(first - 1, last)), laparams=None)):
        upright, turned = [], []
        for g in glyphs(layout):
            a, b, c, d, e, f = g.matrix
            (upright if abs(b) < 1e-6 and abs(c) < 1e-6 and a > 0 else turned).append(g)
        landscape = layout.width > layout.height
        in_margin = [g for g in turned if landscape and g.x0 > layout.width - 75]
        margin_words = [t for _, _, t in words_of(in_margin, vertical=True)] if in_margin else []
        # The turned words of a header (the bands of Table I-10), each placed at the top of its column of glyphs.
        standing = {}
        for g in turned:
            if not (landscape and g.x0 > layout.width - 75):
                standing.setdefault(round(g.x0), []).append(g)
        rows = {}
        for g in upright:
            rows.setdefault(round(g.matrix[5] * 2) / 2, []).append(g)
        extra = {}
        for x, gs in standing.items():
            top = round(max(g.y1 for g in gs) * 2) / 2
            text = "".join(g.get_text() for g in sorted(gs, key=lambda g: g.y0))
            extra.setdefault(top, []).extend((min(g.x0 for g in gs), max(g.x1 for g in gs), t) for t in text.split())
        baselines = sorted(set(rows) | set(extra), reverse=True)
        merged = []
        for y in baselines:
            if merged and merged[-1][0] - y < 2.0:
                merged[-1][1].extend(rows.get(y, []))
                merged[-1][2].extend(extra.get(y, []))
            else:
                merged.append([y, list(rows.get(y, [])), list(extra.get(y, []))])
        lines = []
        for y, gs, more in merged:
            ws = sorted(words_of(gs) + more)
            if not landscape and y > layout.height - 70:
                margin_words.extend(t for _, _, t in ws)
                continue
            lines.append(ws)
        expected = sorted(["EN", "Official", "Journal", "of", "the", "European", "Union", "L",
                           f"{journal}/{number + shift}"])
        found = sorted(t for t in margin_words if not re.fullmatch(r"\d+\.\d+\.\d{4}", t))
        dates = [t for t in margin_words if re.fullmatch(r"\d+\.\d+\.\d{4}", t)]
        if found != expected or len(dates) != 1:
            raise Failed(f"page {number}: the margin holds {sorted(margin_words)}")
        pages.append(Page(number, layout.width, layout.height, lines))
    return pages


def words_of(gs, vertical=False):
    """The words of glyphs on one line (or one vertical line of the margin): cut at a blank glyph or a gap."""
    if vertical:
        # Read from the top down, a column of glyphs at a time; a word ends at a gap of more than 1.2 pt.
        columns = []
        for g in sorted((g for g in gs if not g.get_text().isspace()), key=lambda g: g.x0):
            if columns and g.x0 - columns[-1][0] < 2.0:
                columns[-1][1].append(g)
            else:
                columns.append([g.x0, [g]])
        out = []
        for _, column in columns:
            cur = None
            for g in sorted(column, key=lambda g: -g.y1):
                if cur is not None and cur[0] - g.y1 < 1.2:
                    cur[0] = g.y0
                    cur[1] += g.get_text()
                else:
                    cur = [g.y0, g.get_text()]
                    out.append(cur)
        return [(0, 0, t) for _, t in out]
    # The blank glyphs are left out: the texts of 2021 draw runs of them over the words of a line; a word ends
    # where the next glyph is more than 1.2 pt away, a blank being some 2 pt wide.
    gs = sorted((g for g in gs if not g.get_text().isspace()), key=lambda g: g.x0)
    out = []
    cur = None
    for g in gs:
        t = g.get_text()
        if cur is not None and g.x0 - cur[1] < 1.2:
            cur[1] = g.x1
            cur[2] += t
        else:
            cur = [g.x0, g.x1, t]
            out.append(cur)
    return [tuple(w) for w in out]


def groups(words):
    """The words of a line gathered into cells: a gap of more than 5 pt between two words parts two cells."""
    out = []
    for x0, x1, t in words:
        if out and x0 - out[-1][1] <= 5.0:
            out[-1][1] = x1
            out[-1][2].append(t)
        else:
            out.append([x0, x1, [t]])
    return [(x0, x1, " ".join(ts)) for x0, x1, ts in out]


def text_of(words):
    return " ".join(t for _, _, t in words)


# --- Cells ---------------------------------------------------------------------------------------------------------

def number(text):
    """A number of the text, in the notation of the files: the decimal point, no blank of thousands, the minus `-`,
    the digits as the text writes them, an exponent written out."""
    m = re.fullmatch(r"(– ?|-)?((?:\d{1,3}(?: \d{3})+)|\d+)(?:,(\d+))?(?:E([+-]?\d+))?", text)
    if not m:
        raise Failed(f"{text!r} is not a number")
    whole = m.group(2).replace(" ", "")
    frac = m.group(3) or ""
    if m.group(4) is None:
        out = whole + ("." + frac if frac else "")
    else:
        digits = whole + frac
        point = len(whole) + int(m.group(4))
        if point <= 0:
            out = "0." + "0" * (-point) + digits
        elif point >= len(digits):
            out = digits + "0" * (point - len(digits))
        else:
            out = digits[:point] + "." + digits[point:]
        head, _, tail = out.partition(".")
        out = (head.lstrip("0") or "0") + ("." + tail if tail else "")
    return ("-" if m.group(1) else "") + out


SOFT_DASHES = []  # the hyphens of the amendment read as soft hyphens


def joined(a, b, soft_dash=False):
    """A cell continued on the next line. pdfminer decodes the soft hyphen of the text of 2021 as `-`, where that of
    2015 is U+00AD: in the amendment (`soft_dash`), a hyphen that ends a line within a cell is that soft hyphen
    (`2,7-` / `4`, `Turbo-` / `prop`), and is counted."""
    if a.endswith(SHY):
        return a[:-1] + b
    if soft_dash and a.endswith("-"):
        SOFT_DASHES.append(a + "|" + b)
        return a[:-1] + b
    if a[-1:] in "-/_." or b.startswith("+"):
        return a + b
    return a + " " + b


# --- Reading a table -----------------------------------------------------------------------------------------------

def clusters(cells):
    """The cells of all the lines gathered into columns: the extents of the cells, sorted, two of them in one column
    when they overlap or are less than 3 pt apart (a column is a band that the cells of its rows fill; the cells of
    two columns are 9 pt apart at the least)."""
    out = []
    for x0, x1 in sorted(cells):
        if out and x0 < out[-1][1] + 3.0:
            out[-1][1] = max(out[-1][1], x1)
        else:
            out.append([x0, x1])
    return out


def read_rows(lines, name, present, anchors=None, soft_dash=False):
    """Rows of the body lines of a table (or of a quoted block): the cells of each line placed in the columns that
    the centres of the cells of all its lines make. A row starts with a cell in the first column, but after a first
    cell that ends with a hyphen."""
    width = len(SPEC[name][2])
    lined = [groups(ws) for ws in lines]
    cols = clusters([(x0, x1) for line in lined for x0, x1, _ in line])
    if len(cols) != present:
        if anchors and len(anchors) == present:
            cols = anchors
        else:
            raise Failed(f"Table {name}: the cells make {len(cols)} columns, where {present} are expected: "
                         + " ".join(f"{a:.0f}-{b:.0f}" for a, b in cols))
    if anchors and len(cols) < len(anchors):
        index = []
        for a, b in cols:
            near = min(range(len(anchors)), key=lambda i: abs((anchors[i][0] + anchors[i][1]) / 2 - (a + b) / 2))
            index.append(near)
        if index != sorted(set(index)):
            raise Failed(f"Table {name}: the columns cannot be placed against those of another part")
    else:
        index = list(range(len(cols)))

    def column(x):
        best = min(range(len(cols)), key=lambda i: 0 if cols[i][0] <= x <= cols[i][1]
                   else min(abs(x - cols[i][0]), abs(x - cols[i][1])))
        d = 0 if cols[best][0] <= x <= cols[best][1] else min(abs(x - cols[best][0]), abs(x - cols[best][1]))
        if d > 12.0:
            raise Failed(f"Table {name}: a cell at {x:.0f} in no column")
        return index[best]

    rows = []
    for line in lined:
        cells = {}
        for x0, x1, t in line:
            c = column((x0 + x1) / 2)
            cells[c] = t if c not in cells else cells[c] + " " + t
        if 0 in cells and not (rows and rows[-1][0][-1:] in ("-", SHY)):
            rows.append([cells.get(i, "") for i in range(width)])
        else:
            if not rows:
                raise Failed(f"Table {name}: a line before any row: {line}")
            for c, t in cells.items():
                rows[-1][c] = joined(rows[-1][c], t, soft_dash) if rows[-1][c] else t
    return rows


TYPESET = {}  # the table -> the flap settings the text typesets as a number with a blank of thousands


def normal(name, row):
    out = []
    for (header, kind), value in zip(SPEC[name][2], row):
        if value == "":
            if not kind.endswith("?"):
                raise Failed(f"Table {name}: {header} blank in {row}")
            out.append("")
        elif kind.startswith("n"):
            try:
                out.append(number(value))
            except Failed as failed:
                raise Failed(f"Table {name}, column {header}: {failed}, in the row {row}")
        else:
            if header.startswith("Flap") and re.fullmatch(r"\d{1,3}( \d{3})+", value):
                value = value.replace(" ", "")
                TYPESET[name] = TYPESET.get(name, 0) + 1
            out.append(value)
    return out


def table_pages(pages):
    """The lines of each table of the directive, by its title: name -> [(part, page, lines)]."""
    out = {}
    current = None
    for page in pages:
        for ws in page.lines:
            m = re.fullmatch(r"Table (I-\d+)( \(part (\d)\))?", text_of(ws))
            if m:
                current = (m.group(1), int(m.group(3) or 1))
                out.setdefault(current[0], []).append([current[1], []])
                continue
            if current:
                out[current[0]][-1][1].append((page.number, ws))
    return out


def body_of(name, entries, caption):
    """The header and the body of each page of a table: the body begins at the first line whose first cell lies
    under the header of the first column."""
    by_page = {}
    for number, ws in entries:
        by_page.setdefault(number, []).append(ws)
    out = []
    first_word = SPEC[name][4]
    for k, number in enumerate(sorted(by_page)):
        lines = by_page[number]
        if k == 0:
            if text_of(lines[0]) != caption:
                raise Failed(f"Table {name}, page {number}: the caption is {text_of(lines[0])!r}")
            lines = lines[1:]
        head = [w for ws in lines for w in ws if w[2].startswith(first_word) or w[2] in ("Spec" + SHY,)]
        if not head:
            raise Failed(f"Table {name}, page {number}: no header of the first column")
        x0, x1 = head[0][0], head[0][1]
        start = None
        for i, ws in enumerate(lines):
            g = groups(ws)[0]
            centre = (g[0] + g[1]) / 2
            if x0 - 15 <= centre <= x1 + 15 and not g[2].startswith(first_word) and g[2] not in (
                    "Class", "ID", "Class ID", "tral", "Spec" + SHY):
                start = i
                break
        if start is None:
            raise Failed(f"Table {name}, page {number}: no row")
        out.append((number, [text_of(ws) for ws in lines[:start]], lines[start:]))
    return out


def letters(texts):
    return sorted("".join(texts).replace(" ", "").replace(SHY, ""))


def read_directive(pdf):
    pages = read_text(pdf, 141, 801, "168", 0)
    tables = table_pages(pages)
    out, partial = {}, None
    for name, (file, caption, columns, key, _) in SPEC.items():
        parts = []
        anchors = None
        for part, entries in tables[name]:
            paged = body_of(name, entries, caption)
            layouts = []
            for number, header, body in paged:
                # Pages of one printing hold the same letters in their header, whatever the lines a raised
                # figure (`ft2`) makes.
                if not layouts or letters(layouts[-1][0]) != letters(header):
                    layouts.append([header, []])
                layouts[-1][1].extend(body)
            if name == "I-10":
                if len(layouts) != 2:
                    raise Failed("Table I-10: not two printings")
                if letters(layouts[0][0]) != letters(h for h, _ in columns[:14]) or \
                        letters(layouts[1][0]) != letters(h for h, _ in columns):
                    raise Failed("Table I-10: a header that is not that of the files")
                partial = [normal(name, r) for r in read_rows(layouts[0][1], name, 14)]
                parts.append((part, [normal(name, r) for r in read_rows(layouts[1][1], name, 27)]))
                continue
            if len(layouts) != 1:
                raise Failed(f"Table {name}: the header changes")
            if letters(layouts[0][0]) != letters(h for h, _ in columns):
                raise Failed(f"Table {name}: the header {layouts[0][0]} is not that of the file")
            lined = [groups(ws) for ws in layouts[0][1]]
            cs = clusters([(a, b) for line in lined for a, b, _ in line])
            if len(cs) == len(columns) and anchors is None:
                anchors = cs
            rows = read_rows(layouts[0][1], name, len(columns), anchors)
            parts.append((part, [normal(name, r) for r in rows]))
        out[name] = parts
    return out, partial


# --- The amendment -------------------------------------------------------------------------------------------------

INSTRUCTIONS = [
    ("(a)", "title", None, 0),
    ("(b)", "named", "I-1", 7),
    ("up to the last row of the table are replaced by the following:", "to_end", "I-1", 7),
    ("(c)", "in_place", "I-2", 16),
    ("(d)", "append", "I-2", 16),
    ("(e)", "append", "I-3", 11),
    ("(f)", "append_part_1", "I-4", 10),
    ("(g)", "append_part_2", "I-4", 11),
    ("(h)", "append_part_3", "I-4", 11),
    ("(i)", "append", "I-6", 3),
    ("(j)", "named", "I-7", 7),
    ("the following rows are added:", "after_named", "I-7", 7),
    ("(k)", "append", "I-9", 14),
    ("(l)", "after_138", "I-10", 14),
    ("(m)", "append", "I-10", 14),
]


def read_amendment(pdf):
    pages = read_text(pdf, 40, 78, "269", 64)
    lines = [ws for page in pages for ws in page.lines]
    start = [i for i, ws in enumerate(lines) if text_of(ws) == "(21) Appendix I is amended as follows:"]
    if len(start) != 1:
        raise Failed("the amendment: the point (21) not found once")
    lines = lines[start[0] + 1:]
    # Cut the lines into the texts of the instructions and the quoted blocks.
    pieces = []  # [kind, lines]
    open_block = False
    for ws in lines:
        t = text_of(ws)
        if not open_block and ws and ws[0][2].startswith("‘"):
            open_block = True
            pieces.append(["block", []])
            ws = [(ws[0][0], ws[0][1], ws[0][2][1:])] + ws[1:]
            ws = [w for w in ws if w[2]]
        if open_block:
            closing = [i for i, w in enumerate(ws) if re.search(r"’[;.]?$", w[2])]
            if closing:
                i = closing[-1]
                last = (ws[i][0], ws[i][1], re.sub(r"’[;.]?$", "", ws[i][2]))
                kept = ws[:i] + ([last] if last[2] else [])
                if kept:
                    pieces[-1][1].append(kept)
                open_block = False
                continue
            pieces[-1][1].append(ws)
            continue
        if re.match(r"\([a-m]\) |up to the last row|the following rows are added:", t) or not pieces:
            pieces.append(["text", [t]])
        elif pieces[-1][0] == "block":
            # a cell of the last row of a block, written below the line that closes the quote
            pieces[-1][1].append(ws)
        else:
            pieces[-1][1].append(t)
    out = []
    k = 0
    for lead, kind, name, n in INSTRUCTIONS:
        if pieces[k][0] != "text" or not pieces[k][1][0].startswith(lead) or pieces[k + 1][0] != "block":
            raise Failed(f"the amendment: {pieces[k][1][:1]} where {lead!r} is expected")
        block = pieces[k + 1][1]
        k += 2
        if kind == "title":
            continue
        if kind == "named":
            out.append((kind, name, [t for _, _, t in groups(block[0])] if len(block) == 1 else None))
            continue
        out.append((kind, name, [normal(name, r) for r in read_rows(block, name, n, soft_dash=True)]))
    tail = [p for p in pieces[k:] if p[0] == "block"]
    if tail:
        raise Failed("the amendment: a quoted block after the point (m)")
    return out


# --- The amended tables --------------------------------------------------------------------------------------------

def amended(directive, amendment):
    keyof = lambda name, row: tuple(row[i] for i in SPEC[name][3])  # noqa: E731
    counts = {name: {"rows_2015": {p: len(r) for p, r in parts}, "replaced": 0, "added": 0, "inserted": 0,
                     "renamed": 0} for name, parts in directive.items()}
    parts = {name: {p: list(r) for p, r in ps} for name, ps in directive.items()}
    added_ids = set()
    named = None
    for kind, name, payload in amendment:
        c = counts[name]
        if kind == "named":
            named = payload
            continue
        for row in payload:
            added_ids.add(id(row))
        p = parts[name]
        if kind == "to_end":
            key = tuple(named[i] for i in SPEC[name][3])
            rows = p[1]
            at = [i for i, r in enumerate(rows) if keyof(name, r) == key]
            if len(at) != 1:
                raise Failed(f"Table {name}: the named row {key}")
            c["replaced"] += len(rows) - at[0]
            p[1] = rows[:at[0]] + payload
            c["added"] += len(payload)
        elif kind == "in_place":
            for row in payload:
                at = [i for i, r in enumerate(p[1]) if keyof(name, r) == keyof(name, row)]
                if len(at) != 1:
                    raise Failed(f"Table {name}: the row to replace {keyof(name, row)}")
                p[1][at[0]] = row
                c["replaced"] += 1
        elif kind.startswith("append"):
            part = int(kind[-1]) if kind[-1].isdigit() else 1
            p[part].extend(payload)
            c["added"] += len(payload)
        elif kind in ("after_named", "after_138"):
            key = tuple(named[i] for i in SPEC[name][3]) if kind == "after_named" else ("138",)
            at = [i for i, r in enumerate(p[1]) if keyof(name, r) == key]
            if len(at) != 1:
                raise Failed(f"Table {name}: the row to insert after {key}")
            p[1][at[0] + 1:at[0] + 1] = payload
            c["inserted"] += len(payload)
    final = {}
    twice = {}
    for name in SPEC:
        rows = [r for part in sorted(parts[name]) for r in parts[name][part]]
        for r in rows:
            if r[0] == "737MAX8":
                if id(r) not in added_ids:
                    raise Failed("737MAX8 in a row of 2015")
                r[0] = "7378MAX"
                counts[name]["renamed"] += 1
        seen = {}
        for i, r in enumerate(rows):
            seen[keyof(name, r)] = i
        final[name] = [r for i, r in enumerate(rows) if seen[keyof(name, r)] == i]
        twice[name] = [list(keyof(name, r)) for i, r in enumerate(rows) if seen[keyof(name, r)] != i]
    return final, counts, twice


# --- Comparing -----------------------------------------------------------------------------------------------------

def main():
    if len(sys.argv) != 4:
        print(__doc__)
        return 2
    directive_pdf, amendment_pdf, folder = sys.argv[1:]
    failures = []
    with open(os.path.join(folder, "description.toml"), "rb") as f:
        desc = tomllib.load(f)
    for text, pdf in zip(desc["texts"], (directive_pdf, amendment_pdf)):
        with open(pdf, "rb") as f:
            if hashlib.sha256(f.read()).hexdigest() != text["sha256"]:
                failures.append(f"{pdf}: its SHA-256 is not that of the description")
    try:
        directive, partial = read_directive(directive_pdf)
        amendment = read_amendment(amendment_pdf)
        final, counts, twice = amended(directive, amendment)
    except Failed as failed:
        print(f"check.py: FAILED: {failed}")
        return 1
    # The choices are a key of the document, before its first table (a key after a table header would
    # be one of that table).
    if not isinstance(desc.get("choices"), list) or len(desc["choices"]) < 8:
        failures.append("the description gives no list of its choices at its head")
    files = {f["table"]: f for f in desc["files"]}
    total_cells = 0
    for name, (file, _, columns, _, _) in SPEC.items():
        path = os.path.join(folder, file)
        with open(path, "rb") as f:
            data = f.read()
        entry = files[name]
        problems = []
        if hashlib.sha256(data).hexdigest() != entry["sha256"]:
            problems.append("its SHA-256 is not that of the description")
        rows = list(csv.reader(data.decode("utf-8").splitlines()))
        if rows[0] != [h for h, _ in columns]:
            problems.append(f"its header is {rows[0]}")
        body = rows[1:]
        if len(body) != len(final[name]):
            problems.append(f"{len(body)} rows, where the texts give {len(final[name])}")
        for i, (a, b) in enumerate(zip(body, final[name])):
            if a != b:
                problems.append(f"row {i + 2}: {a} in the file, {b} in the texts")
            total_cells += len(a)
        c = counts[name]
        expected = {"rows": len(final[name]), "rows_replaced_2021": c["replaced"], "rows_added_2021": c["added"],
                    "rows_inserted_2021": c["inserted"], "rows_renamed_737MAX8": c["renamed"],
                    "keys_held_twice": len(twice[name]), "keys_left_out": twice[name]}
        if name == "I-4":
            for p, n in c["rows_2015"].items():
                expected[f"rows_2015_part_{p}"] = n
        else:
            expected["rows_2015"] = c["rows_2015"][1]
        expected["flap_settings_typeset_as_numbers"] = TYPESET.get(name, 0)
        for k, v in expected.items():
            if entry.get(k) != v:
                problems.append(f"{k} is {entry.get(k)!r} in the description, {v!r} in the texts")
        print(f"check.py: {name}: {len(body)} rows, " + ("same" if not problems else f"{len(problems)} DIFFERENT"))
        for p in problems[:20]:
            print(f"    {p}")
        failures.extend(f"{name}: {p}" for p in problems)
    full = {r[0]: r for r in final["I-10"]}
    compared = 0
    for r in partial:
        if full.get(r[0], [None] * 14)[:14] != r[:14]:
            failures.append(f"I-10: the class {r[0]} differs between the two printings")
        compared += 14
    if desc["table_i10"]["cells_compared_between_the_two_printings"] != compared:
        failures.append("I-10: the cells compared between the two printings")
    eleven = [r[0] for r in final["I-10"] if any(v == "" for v in r[3:])]
    if desc["table_i10"]["classes_with_11_bands"] != eleven:
        failures.append("I-10: the classes with 11 bands")
    print(f"check.py: the hyphens of the amendment read as soft hyphens: {len(SOFT_DASHES)} ({', '.join(SOFT_DASHES)})")
    print(f"check.py: {total_cells} cells and the counts of the description compared, "
          + ("all the same" if not failures else f"{len(failures)} DIFFERENT"))
    return 0 if not failures else 1


if __name__ == "__main__":
    sys.exit(main())
