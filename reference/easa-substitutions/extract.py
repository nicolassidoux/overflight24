"""Extracts the columns the program reads from the spreadsheet "ANP aircraft substitutions" of EASA.

Usage: python3 -I extract.py substitutions.xlsx <folder>
"""

import csv
import hashlib
import sys
import xml.etree.ElementTree as ElementTree
import zipfile
from pathlib import Path

SHA256 = "2691383eecae1bafb9995e315da1a817dc57c3f0390251ed403396784cd54ac2"
MAIN = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
# Of each tab: its sheet, its file, its columns kept with their headers.
TABS = [
    ("sheet3", "by_code.csv", {"B": "ICAO_CODE", "D": "ANP_PROXY"}),
    (
        "sheet2",
        "by_configuration.csv",
        {
            "C": "ICAO_CODE",
            "E": "AIRFRAME_TYPE",
            "Q": "ANP_PROXY",
            "R": "DELTA_DEP_dB",
            "S": "DELTA_APP_dB",
        },
    ),
]


def rows(xml, strings):
    """The texts of the cells of each row that has some, by the letters of their columns."""
    for row in ElementTree.fromstring(xml).iter(MAIN + "row"):
        cells = {}
        for cell in row:
            value = cell.findtext(MAIN + "v")
            if value is not None:
                text = strings[int(value)] if cell.get("t") == "s" else value
                if text.strip():
                    cells[cell.get("r").rstrip("0123456789")] = text.strip()
        if cells:
            yield cells


def main():
    source, folder = Path(sys.argv[1]), Path(sys.argv[2])
    if hashlib.sha256(source.read_bytes()).hexdigest() != SHA256:
        sys.exit(f"{source}: not the release of 2018-02-22")
    with zipfile.ZipFile(source) as book:
        shared = ElementTree.fromstring(book.read("xl/sharedStrings.xml"))
        strings = [
            "".join(text.text or "" for text in entry.iter(MAIN + "t"))
            for entry in shared.iter(MAIN + "si")
        ]
        for sheet, name, columns in TABS:
            header, *body = rows(book.read(f"xl/worksheets/{sheet}.xml"), strings)
            if any(header[letter] != title for letter, title in columns.items()):
                sys.exit(f"{sheet}: other columns than expected")
            with open(folder / name, "w", encoding="utf-8", newline="") as file:
                table = csv.writer(file, lineterminator="\n")
                table.writerow(columns.values())
                # A cell that lacks stops the extraction.
                table.writerows([row[letter] for letter in columns] for row in body)
            print(f"{name}: {len(body)} rows")


main()
