"""Where the processor time of a profile of samply goes.

usage: python3 -I profile.py PROFILE.json.gz [FUNCTION...]
The profile is recorded with `--unstable-presymbolicate`. Tells the processors busy at each second, the functions by the
time they take themselves, then with what they call; and for each FUNCTION, a part of a name, who calls it.
"""

import bisect
import collections
import gzip
import json
import sys

path, targets = sys.argv[1], sys.argv[2:]
profile = json.load(gzip.open(path))
symbols = json.load(open(path.replace(".json.gz", ".json.syms.json")))
strings = symbols["string_table"]
known = {
    library["debug_name"]: sorted((s["rva"], strings[s["symbol"]]) for s in library["symbol_table"])
    for library in symbols["data"]
}
libraries = [library["debugName"] for library in profile["libs"]]
alone, whole, busy = collections.Counter(), collections.Counter(), collections.Counter()
callers = {target: collections.Counter() for target in targets}


def names_of(thread):
    """The name of the function of each frame of a thread."""
    frames, functions, resources = thread["frameTable"], thread["funcTable"], thread["resourceTable"]
    names = []
    for function, address in zip(frames["func"], frames["address"]):
        resource = functions["resource"][function]
        name = "?"
        if resource is not None and resource >= 0:
            library = libraries[resources["lib"][resource]]
            table = known.get(library, [])
            i = bisect.bisect_right(table, address, key=lambda symbol: symbol[0]) - 1
            name = table[i][1] if i >= 0 else library
        names.append(name)
    return names


for thread in profile["threads"]:
    samples, stacks, names = thread["samples"], thread["stackTable"], names_of(thread)
    now = 0.0
    for i, stack in enumerate(samples["stack"]):
        now = samples["time"][i] if samples.get("time") else now + samples["timeDeltas"][i]
        seconds = (samples["threadCPUDelta"][i] or 0) / 1e6
        if stack is None or seconds == 0:
            continue
        chain = []
        while stack is not None:
            chain.append(names[stacks["frame"][stack]])
            stack = stacks["prefix"][stack]
        busy[int(now / 1000)] += seconds
        alone[chain[0]] += seconds
        whole.update(dict.fromkeys(chain, seconds))
        for target in targets:
            at = next((k for k, name in enumerate(chain) if target in name), None)
            if at is not None:
                ours = [name[-70:] for name in chain[at + 1 :] if "overflight::" in name]
                callers[target][" < ".join(ours[:3])] += seconds


def tell(title, counter, count):
    print(f"\n{title}")
    for name, seconds in counter.most_common(count):
        print(f"{seconds:8.2f} s  {name[:140]}")


print(f"{sum(busy.values()):.1f} s of processor; processors busy, by second:")
print(" ".join(f"{busy[second]:.1f}" for second in range(min(busy), max(busy) + 1)))
tell("By itself", alone, 25)
tell("With what it calls", collections.Counter({n: s for n, s in whole.items() if "overflight::" in n}), 40)
for target in targets:
    tell(f"Who calls {target}", callers[target], 6)
