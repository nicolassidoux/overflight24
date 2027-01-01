# Overflight

Aircraft noise map around a place, computed from observed ADS-B tracks. One command, one fixed
workflow, one HTML page. How the noise is computed: `docs/METHOD.md`.
What is being built now: `docs/PLAN.md`, while it exists.

## Principles, in order

1. **Correctness.** Refuse with a clear error rather than give a plausible wrong result. The same
   input gives the same output, whatever the number of threads, on Linux and on Windows.
2. **Elegance.** The simplest code for today's need. No abstraction for a hypothetical future: the
   code is changed when the need comes.
3. **Performance.** Every core busy and the memory bounded, by design and measured at every run: an
   under-use of the cores is always investigated, then removed or explained to the author. Any other
   optimisation, only where a measurement shows that it matters.

Precision is that of the subject: areas of tens of kilometres, levels uncertain by decibels.

## Working

- The author decides what the program does, its dependencies, the commits and the pushes.
- A suggestion for later goes in an issue on GitHub, in English: what was seen, the idea, what is to settle first.
- A change of method updates `docs/METHOD.md` in the same commit.
- Before saying "done": `cargo fmt --all --check`, `cargo clippy --all-targets --all-features -- -D warnings`,
  `cargo test --all`. Say what was not run.
- A change of the page (`src/page/`, `src/page.rs`) is tried on a page just made, in Chrome, in Firefox and in WebKit, the engine
  of Safari: every metric, a click on the map, the links.
- A change that can move the levels is compared with the reference map: Munich (`MUC`), July 2026, 100 km, cells of 100 m.
- Data built into the program tell where they come from, in the same commit: published, chosen by us or measured by us, and
  why. In short beside the code that reads them, in full in the README of their folder in `reference/`.
- Heavy work (`cargo`, a run of the program) goes under `nice -n 19 ionice -c3`.
- An agent runs the program with `--no-browser`: without it, the page opens in the author's browser at the end.
- Temporary files go in the scratchpad.
- Code, documents and commit messages are in English. Talk to the author in their language,
  informally, in plain words: they do not read the code.

## Tickets

The work is cut into tickets, one at a time, on the branch `WIP`. A ticket has a short title, no number
and no folder: its title is the first line of its commit.

1. *Design*: discuss, challenge, touch no code. For a large change the outcome is a short
   `docs/PLAN.md`, whose steps are the tickets; it is deleted with the last one.
2. *Build*: after the author's go. When the work is finished and the checks pass, just before proposing to close the ticket, a
   subagent that has not seen the reasoning reviews all its changes: errors first, then what can be simpler, then what departs
   from `docs/METHOD.md`. **It is called only after the author's yes, asked each time, and once a ticket**, for their
   budget: not after each step, nor again on what its remarks changed. Each remark is verified, then treated or set aside
   with its reason, the checks are run again, and the author is told both. Not for a ticket of documents only, nor for a
   change of a few lines.
3. *Close*: only when the author asks, and that request is the go for the whole sequence, each command
   run alone: commit on `WIP`; `git push origin WIP`; `git checkout main`; `git merge --ff-only WIP`;
   `git push origin main`; `git branch -d WIP`; `git push origin --delete WIP`. The next ticket creates
   `WIP` again from `main`. Stop and tell the author if a step fails.

## Releases

A release follows the skill `release`, started by the author alone. That is their go for its commits, its pushes, its mutation
pass and its code review, but not for the publication, which is asked each time.

## Mutation tests

**No new version is released without one**: it is a step of the skill `release`, run with the skill
`mutation-testing`, and its survivors are treated (a test added, or a reason given). Tickets do not need
one. The tag `mutation-baseline` marks the last commit so tested and treated: a pass covers only what
changed since. Once a pass is treated and committed, and only then, the tag moves:
`git tag -f mutation-baseline <commit>`, then `git push --force origin mutation-baseline`.
