#!/usr/bin/env python3
"""Tries the mutants of one file in a few minutes, to find its survivors before the pass does. Linux only.

    ahead.py FILE TESTS WORK [--skip TEST] [--lines FIRST-LAST] [--jobs N]

From the root of the repository: FILE is a source file, TESTS the names of the tests to run (a part of them, as for
`cargo test`), WORK a folder outside the repository, kept from one call to the next.

`cargo mutants` builds the program again for each mutant. Here one build holds them all: each is a copy of its function, and
the variable MUTANT tells which copy is called. The list of the mutants is that of `cargo mutants`; those that do not compile
are left out by building again without them. What this cannot try is told by a line NOT TRIED.

It keeps to the limits of the skill: the lowest priority, a cap on the memory of all it starts, and as many tries at once as
the memory and half the cores allow. A try that the cap stopped is told by OUT OF MEMORY: it says nothing of its mutant.
"""

import argparse
import concurrent.futures
import os
import re
import resource
import signal
import subprocess
import sys
import time
from pathlib import Path

FUNCTION = re.compile(r"\s*(?:pub(?:\(\w+\))? )?(?:const )?(?:unsafe )?fn (\w+)")
GB = 1 << 30
# A test that loops or allocates without end is stopped; the tests reserve many more addresses than they use.
ADDRESSES = 12 * GB
# Of memory: what a try may take, what is left to the other programs, and the least to begin with.
A_TRY, FOR_OTHERS, LEAST = 4 * GB, GB, 4 * GB
# Tells the program, once begun again under its limits, how much memory it has.
BUDGET = "AHEAD_BUDGET"
CHOICE = """fn mutant() -> usize {
    static CHOSEN: std::sync::LazyLock<usize> =
        std::sync::LazyLock::new(|| std::env::var("MUTANT").map_or(0, |n| n.parse().unwrap()));
    *CHOSEN
}
"""


class NotTried(Exception):
    pass


def indent(line):
    return len(line) - len(line.lstrip())


def function_around(lines, at):
    """The first and the last line of the function that holds a line."""
    for first in range(at, -1, -1):
        if FUNCTION.match(lines[first]):
            end = " " * indent(lines[first]) + "}"
            last = next((i for i in range(first, len(lines)) if lines[i] == end), -1)
            if last >= at:
                return first, last
    raise NotTried("not in a function")


def parent(lines, first):
    """The line of the block that holds a function, if it is not at the top."""
    for i in range(first - 1, -1, -1):
        line = lines[i]
        if line.strip() and indent(line) < indent(lines[first]) and not line.strip().startswith(("//", "#")):
            return line
    return ""


def mutated(lines, first, brace, last, at, column, what):
    """The lines of a function once changed."""
    copy = lines[first : last + 1]
    if " in " not in what:
        value = re.match(r"replace .+? with (.*)$", what)
        if not value:
            raise NotTried("a change not known")
        return [*lines[first : brace + 1], value[1], lines[last]]
    change, line = what.rsplit(" in ", 1)[0], lines[at]
    if change.startswith("delete match arm"):
        end = at
        if not line.endswith(","):
            closing = re.compile(" " * column + r"[}\])]")
            while not closing.match(lines[end]):
                end += 1
        del copy[at - first : end + 1 - first]
        return copy
    if found := re.match(r"replace match guard (.*) with (\w+)$", change):
        old, new = found.groups()
    elif found := re.match(r"replace (\S+) with (\S+)$", change):
        old, new = found.groups()
    elif found := re.match(r"delete (\S)$", change):
        old, new = found[1], ""
    else:
        raise NotTried("a change not known")
    if not line[column:].startswith(old):
        raise NotTried("not found at its place")
    copy[at - first] = line[:column] + new + line[column + len(old) :]
    return copy


def call_of(signature, name, owner):
    """How a function calls a copy of it with its own arguments."""
    start = re.search(r"fn \w+(?:<[^(]*>)?\(", signature).end() - 1
    depth, parts = 0, [""]
    for char in signature[start:].replace("->", "  "):
        depth -= char in ")]>"
        if depth == 0 and char == ")":
            break
        if depth == 1 and char == ",":
            parts.append("")
        elif depth >= 1:
            parts[-1] += char
        depth += char in "([<"
    # A pattern, such as (x, y), serves as the value it takes apart.
    arguments = [re.sub(r"\bmut ", "", part.split(": ")[0]).strip() for part in parts if ": " in part]
    constants = re.findall(r"const (\w+):", signature.split("(")[0])
    turbofish = f"::<{', '.join(constants)}>" if constants else ""
    before = "self." if re.search(r"\(\s*&?(?:mut )?self\b", signature) else "Self::" if owner else ""
    return f"{before}{name}{turbofish}({', '.join(arguments)})"


def with_all(source, mutants):
    """The source with every mutant, by its number, and those that cannot be tried."""
    lines, copies, not_tried = source.split("\n"), {}, []
    for number, name in mutants:
        _, at, column, what = name.split(":", 3)
        at, column, what = int(at) - 1, int(column) - 1, what.strip()
        try:
            first, last = function_around(lines, at)
            owner = parent(lines, first)
            if not owner.startswith("impl"):
                owner = ""
            if re.search(r" for \w", owner):
                raise NotTried("a method of a trait")
            brace = next(i for i in range(first, last) if lines[i].endswith("{"))
            signature = " ".join(lines[first : brace + 1])
            if "-> impl" in signature:
                raise NotTried("its function gives an `impl`")
            copy = mutated(lines, first, brace, last, at, column, what)
        except NotTried as why:
            not_tried.append(f"{name} ({why})")
            continue
        new = f"{FUNCTION.match(lines[first])[1]}_{number}"
        copy[0] = re.sub(r"fn \w+", f"fn {new}", copy[0], count=1)
        copies.setdefault((first, brace, last), []).append((number, call_of(signature, new, owner), copy))
    for (_, brace, last), of_function in sorted(copies.items(), reverse=True):
        added = [line for _, _, copy in of_function for line in ["#[allow(unused)]", *copy]]
        lines[last + 1 : last + 1] = added
        arms = " ".join(f"{number} => return {call}," for number, call, _ in of_function)
        lines[brace] += f" match mutant() {{ {arms} _ => {{}} }}"
    text = "\n".join(lines)
    tests = re.search(r"#\[cfg\(test\)\]\n(?:pub(?:\(\w+\))? )?mod tests", text)
    if not tests:
        sys.exit("the file has no module of tests to put the choice before")
    return text[: tests.start()] + CHOICE + text[tests.start() :], not_tried


def refused(file, output):
    """The numbers of the copies that the compiler refuses; stops if an error is elsewhere."""
    lines, numbers, others = Path(file).read_text().split("\n"), set(), []
    for block in output.split("\n\n"):
        if not re.search(r"(?m)^error", block) or "could not compile" in block:
            continue
        number = None
        if place := re.search(rf"--> {re.escape(file)}:(\d+):", block):
            above = (FUNCTION.match(line) for line in reversed(lines[: int(place[1])]))
            name = next((found[1] for found in above if found), "")
            number = re.search(r"_(\d+)$", name)
        if number:
            numbers.add(int(number[1]))
        else:
            others.append(block)
    if others or not numbers:
        sys.exit("\n\n".join(others[:3]) or output[-3000:])
    return numbers


def limited():
    """Begins the program again under its limits, unless it is; gives the memory it has."""
    if budget := os.environ.get(BUDGET):
        return int(budget)
    known = dict(line.split(":") for line in Path("/proc/meminfo").read_text().splitlines())
    budget = int(known["MemAvailable"].split()[0]) * 1024 - FOR_OTHERS
    if budget < LEAST:
        sys.exit(f"too little memory: {budget / GB:.1f} GB, {LEAST // GB} at least")
    scope = ["systemd-run", "--user", "--scope", "--quiet", "-p", f"MemoryMax={budget}", "-p", "OOMPolicy=continue"]
    lowest = ["-p", "CPUWeight=1", "-p", "IOWeight=1", "nice", "-n", "19", "ionice", "-c3"]
    os.environ[BUDGET] = str(budget)
    os.execvp(scope[0], [*scope, *lowest, sys.executable, *sys.argv])


def main():
    arguments = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    arguments.add_argument("file")
    arguments.add_argument("tests")
    arguments.add_argument("work", type=lambda text: Path(text).resolve())
    arguments.add_argument("--skip", default="no_such_test")
    arguments.add_argument("--lines", default="1-1000000")
    arguments.add_argument("--jobs", type=int, default=os.cpu_count(), help="at most; fewer if the memory is short")
    given = arguments.parse_args()
    budget = limited()
    jobs = max(1, min(given.jobs, budget // A_TRY, os.cpu_count() // 2))
    root, tree = Path.cwd(), given.work / "ahead-tree"
    if given.work.is_relative_to(root):
        sys.exit("WORK is in the repository")
    first, last = map(int, given.lines.split("-"))
    listed = subprocess.run(["cargo", "mutants", "--list", "-f", given.file], capture_output=True, text=True, check=True)
    names = [name for name in listed.stdout.splitlines() if name.startswith(given.file + ":")]
    mutants = [(i, name) for i, name in enumerate(names, 1) if first <= int(name.split(":")[1]) <= last]
    if not mutants:
        sys.exit("no mutant there")

    # The tracked files as they are now: the repository itself is never changed.
    tree.mkdir(parents=True, exist_ok=True)
    tracked = subprocess.run(["git", "ls-files", "-z"], capture_output=True, check=True).stdout
    subprocess.run(["rsync", "-a", "--from0", "--files-from=-", ".", str(tree)], input=tracked, check=True)
    source = (root / given.file).read_text()
    os.chdir(tree)
    # Without the incremental cache, which breaks the link once a build was refused.
    of_build = {"CARGO_TARGET_DIR": str(given.work / "ahead-target"), "CARGO_INCREMENTAL": "0", "CARGO_PROFILE_TEST_DEBUG": "0"}
    build = ["cargo", "test", "--no-run"]
    not_compiled = []
    while True:
        text, not_tried = with_all(source, mutants)
        Path(given.file).write_text(text)
        built = subprocess.run(build, env=os.environ | of_build, capture_output=True, text=True)
        if built.returncode == 0:
            break
        numbers = refused(given.file, built.stderr)
        not_compiled += [name for number, name in mutants if number in numbers]
        mutants = [(number, name) for number, name in mutants if number not in numbers]
    Path(given.file).write_text(source)
    binary = re.search(r"Executable .*\((.*)\)", built.stderr)[1]

    # The files of the tests, apart from those of the other programs.
    temporary = given.work / "ahead-tmp"
    temporary.mkdir(exist_ok=True)

    def passes(number, seconds):
        try:
            done = subprocess.run(
                [binary, given.tests, "--skip", given.skip],
                env=os.environ | {"MUTANT": str(number), "TMPDIR": str(temporary)},
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                timeout=seconds,
                preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_AS, (ADDRESSES, ADDRESSES)),
            )
        except subprocess.TimeoutExpired:
            return False, 0
        if done.returncode == -signal.SIGKILL:
            return None, 0
        ran = re.search(rb"(\d+) passed", done.stdout)
        return done.returncode == 0, int(ran[1]) if ran else 0

    begun = time.monotonic()
    good, count = passes(0, 600)
    if not good or count == 0:
        sys.exit("without a mutant, the tests fail or there is none")
    seconds = max(10, 10 * (time.monotonic() - begun))
    tried = [(number, name) for number, name in mutants if not any(line.startswith(name + " (") for line in not_tried)]
    for title, some in [("NOT TRIED", not_tried), ("DOES NOT COMPILE", not_compiled)]:
        for name in some:
            print(title, name)
    survivors, killed = 0, 0
    print(f"{jobs} tries at once, {budget / GB:.0f} GB of memory", flush=True)
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        verdicts = pool.map(lambda mutant: passes(mutant[0], seconds)[0], tried)
        # Told as they come, in the order of the file.
        for done, ((_, name), survives) in enumerate(zip(tried, verdicts), 1):
            if survives is None:
                killed += 1
                print("OUT OF MEMORY", name, flush=True)
            if survives:
                survivors += 1
                print("SURVIVES", name, flush=True)
            if done % 20 == 0:
                print(f"{time.strftime('%H:%M')} {done} of {len(tried)} tried, {survivors} survive", flush=True)
    print(
        f"{len(tried)} tried on {count} tests: {len(tried) - survivors - killed} caught, {survivors} survive; "
        f"{len(not_compiled)} do not compile, {len(not_tried)} not tried, {killed} out of memory"
    )


main()
