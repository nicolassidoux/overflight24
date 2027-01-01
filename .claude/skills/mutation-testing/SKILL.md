---
name: mutation-testing
description: "How to run, size or resume a cargo-mutants pass on this repository without filling the disk or exhausting the memory, and how to find the survivors of one file in minutes. Load it before starting or resuming any pass. It replaces the plugin skill of the same name, which is older."
---

# A mutation pass

When a pass is run, and when the tag `mutation-baseline` moves: `CLAUDE.md`, *Mutation tests*.

`cargo mutants` changes the code one small step at a time and runs the tests. A mutant that survives is code that no test
constrains. First tell the author how many mutants there are (`--list`) and wait for their go.

## First: the survivors in minutes

`ahead.py`, beside this file, finds the survivors of a file in minutes where the pass takes hours: one build holds all its
mutants, and a variable chooses the one that each run of the tests meets. On Linux, from the root of the repository:

```
python3 .claude/skills/mutation-testing/ahead.py src/tracks.rs tracks:: /dev/shm/overflight-ahead
```

**Run it alone, first, on every file that changed**, with `OVERFLIGHT_TEST_CARD=1`; treat its survivors; only then start the
pass, which so has all the tests from its beginning. It works on a copy, with the tests as they are now: run it again to see
the new ones catch.

- It does not replace the pass, whose results alone count for a release. It does not try the constants, the methods of a trait
  nor the functions that give an `impl` (`NOT TRIED`), and runs only the tests named: a survivor may be caught by those of
  another file.
- On `src/terrain.rs`, at fb13471, its verdicts were those of the pass for the 123 mutants that both had judged.
- The time is that of the tests named: a few minutes for the 300 mutants of `src/tracks.rs`, 27 for the 166 of
  `src/exposure/gpu.rs`, which beside the pass would have taken nearly two hours.
- It sets the limits below by itself, priority, memory and jobs; a mutant told `OUT OF MEMORY` is to be tried again.
- `--skip` leaves out a slow test, `--lines` keeps a part of the file. Empty its folder at the end.

### Tests that catch

Four habits of the tests let mutants through:

- A tolerance hides the small errors: beside a comparison within 0.2 dB, test the function itself, on exact values.
- An expected value taken from a constant of the program changes with its mutant: write the number.
- A map where every tile is reached, a list read at once, a packet never full: choose an input that goes past each limit.
- A test on several threads may catch a mutant one time and miss it the next, by the order of the work: when `ahead.py` and the
  pass disagree, run it several times, then test the state itself on one thread.

## Then the pass: from a copy, never from the repository

The tool copies the whole tree for each job, ignored files included: `data/` alone would fill the disk. The slashes that
begin the excludes matter: without them, a folder of the same name deeper in the tree is left out too.

```
rsync -a --exclude /target --exclude /data --exclude /artefacts --exclude /reports \
  --exclude /secrets --exclude 'mutants.out*' ./ <scratchpad>/run-tree/
cd <scratchpad>/run-tree
git add --intent-to-add .
git diff mutation-baseline > <scratchpad>/pass.diff
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_BUILD_JOBS=<cores / jobs> OVERFLIGHT_TEST_CARD=1 \
  RUSTC_BOOTSTRAP=1 cargo mutants --in-diff <scratchpad>/pass.diff --jobs <n> --output <results> \
  -- -- -Z unstable-options --fail-fast
```

- `<results>` is a folder that a restart keeps, outside the repository: the scratchpad may be in memory.
- `--fail-fast` stops at the first test that fails: the same verdict, much sooner.
- `OVERFLIGHT_TEST_CARD` makes the test of the graphics card fail where no card can be used. Without it, that test passes,
  and every mutant that makes the card unusable survives. Leave it out on a computer without a card: these mutants are then
  not tested, which is told to the author.
- `--in-diff` ignores test code. When only tests changed, name the files under test with `-f` instead.

## Limits, not optional

A mutant may loop or allocate without end. On Linux:

- **Budget**: `MemAvailable` just before the pass, less 1 GB. Under 4 GB, do not start.
- **Jobs**: the budget divided by 4 GB (by 7 with the copies in memory), at most half the cores.
- **Cap**: a scope of its own, `systemd-run --user --scope -p MemoryMax=<budget> -p CPUWeight=1 -p IOWeight=1`, the command
  under `nice -n 19 ionice -c3`, and `ulimit -v` at half the budget, between 6 and 12 GB. No `MemoryHigh`.
- **`TMPDIR`**: a folder of its own in `/dev/shm`, much faster than the disk. It has a quota, met once at 12 GB: watch `df`.
  Too tight, resume with fewer jobs; on the disk (`target/`) only if one job does not fit. Empty that folder at the end.

On Windows, run it inside WSL, from a clone in the WSL filesystem.

## Watch it

At each start and at each resume, without being asked:

- Check the memory in the first minutes.
- Tell the author every 15 minutes the mutants tested, the survivors, the pace, the time left and the memory.
- Leave a watch in the background that wakes you when the pass ends, when the memory or `/dev/shm` runs short, when nothing
  has moved for 15 minutes, when timeouts pile up, or when the kernel tells an error of a disk. Wait on the scope or the
  process id, never on a name.

Treat the survivors as they come, without waiting for the end: the pass works on its own copy, so tests can be written in the
repository meanwhile. A new test is only known to catch its mutant once this one is tested again, with the tests copied into
the tree of the pass: at the next resume, or in the last short pass. Run `cargo` under `nice` and sparingly: a loaded machine
makes false timeouts.

## Stop and resume

To stop: stop the scope, then copy to the folder of the results `mutants.out/`, the scripts, `pass.diff` and the tree. Only the
mutants being tested are lost. Tell the author when the computer can be restarted.

**A resume begins with the mutants never tested**, not with the survivors, which `--iterate` alone would put first:

1. Make the tree and `pass.diff` again, with the tests written since. The names given by `--list` must be the same as before: if
   the program changed, the verdicts on its changed lines no longer hold.
2. Put `mutants.out/` aside, and make a new one that holds the former `lock.json` and a `caught.txt` with every name already
   judged, survivors included.
3. Run the same command with `--iterate`; it tells how many mutants are left. Add the counts of each part for the points.

The survivors that got a test are tested again at the very end, in a short pass.

## Results

Read `mutants.out/`, not the exit code.

**Examine each timeout in the code as it comes**, like a survivor: `timeout.txt` does not tell a loop without end from tests
slowed by a loaded machine. If the mutant can loop without end or wait for ever (a step that no longer moves on, an end never
seen), it counts as caught, and the author is told why. If not, it is not judged: test it again on a quiet machine.

Each survivor gets a test, or a reason to be left (equivalent, or not worth a test) told to the author and written in the
commit message. If the fixes change code under test, run one more pass on what changed since the first, not on the whole
diff: keep a copy of the tree as it was mutated, and diff against it.

## Clean up

Once the survivors are treated and committed, and `mutation-baseline` has moved, nothing of the pass serves any more: delete the
folder of the results with the parts put aside, the tree, `pass.diff`, the scripts, and every `mutants.out*` of the repository. Look
inside first: what is not of this pass stays, and the author is told. Never before the tag has moved: a resume needs them.
