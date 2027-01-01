"""Puts the program just built in an archive, with its licence and those of all it contains.

    cargo build --release --locked
    python .github/package.py linux-x86_64

makes `target/dist/overflight-<version>-linux-x86_64.tar.gz`, or a `.zip` on Windows. It fails if the program does not tell the
version of `Cargo.toml`, or if something in it comes without the text of its licence.
"""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

LICENCE = re.compile(r"(licen[cs]e|copying|notice|unlicense)", re.IGNORECASE)


def output(*command):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def licences_of_the_crates():
    """The text of every licence of every crate in the program: neither those of the tests nor those of the build alone."""
    packages = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    folders = {(p["name"], p["version"]): Path(p["manifest_path"]).parent for p in packages if p["source"]}
    tree = output("cargo", "tree", "--locked", "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    # A line is `name v1.2.3`, followed by its folder for the program itself.
    crates = {(name, version[1:]) for name, version, *_ in map(str.split, tree.splitlines())}
    for name, version in sorted(crates & folders.keys()):
        folder = folders[name, version]
        # In the folders inside too: the C library in `libdeflate-sys` has its own.
        files = sorted(f for f in folder.rglob("*") if f.is_file() and LICENCE.match(f.name) and f.suffix != ".rs")
        if not files:
            sys.exit(f"{name} {version} comes without the text of its licence")
        for file in files:
            yield f"{name} {version}, {file.relative_to(folder).as_posix()}", file


def main(system):
    windows = sys.platform == "win32"
    program = Path("target/release", "overflight.exe" if windows else "overflight").resolve()
    version = re.search(r'^version = "(.+)"$', Path("Cargo.toml").read_text(encoding="utf-8"), re.MULTILINE)[1]
    told = output(program, "--version").strip()
    if told != f"overflight {version}":
        sys.exit(f"the program tells `{told}`, and Cargo.toml {version}")

    dist = Path("target/dist")
    shutil.rmtree(dist, ignore_errors=True)
    name = f"overflight-{version}-{system}"
    folder = dist / name
    folder.mkdir(parents=True)
    shutil.copy(program, folder)
    shutil.copy("LICENSE", folder / "LICENSE.txt")
    # The standard library of Rust is in the program too.
    sysroot = Path(output("rustc", "--print", "sysroot").strip())
    shutil.copy(sysroot / "share/doc/rust/COPYRIGHT-library.html", folder / "THIRD-PARTY-RUST-LIBRARY.html")
    texts = [*licences_of_the_crates(), ("Leaflet 1.9.4, carried by the pages", Path("src/page/leaflet/LICENSE"))]
    with open(folder / "THIRD-PARTY.txt", "w", encoding="utf-8") as third_party:
        third_party.write("The licences of what the program contains besides its own code.\n")
        third_party.write("Those of the standard library of Rust are in THIRD-PARTY-RUST-LIBRARY.html.\n")
        for title, file in texts:
            line = "=" * 100
            third_party.write(f"\n{line}\n{title}\n{line}\n\n{file.read_text(encoding='utf-8').strip()}\n")
    print(shutil.make_archive(str(folder), "zip" if windows else "gztar", dist, name))
    shutil.rmtree(folder)


main(sys.argv[1])
