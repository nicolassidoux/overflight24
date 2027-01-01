---
name: release
description: "The whole workflow of a release of this repository, from the optimisation to the publication: it chains the other skills, chooses the version number, has the programs built and tried, and publishes after the author's confirmation. Load it when the author asks for a release, or to resume one."
disable-model-invocation: true
---

# A release

The author starts it, and that is the go for all of it: the commits, the pushes, the size of the mutation pass, the code review.
Go from one step to the next without asking. **Stop and ask only** when a prerequisite is missing, when a decision is the
author's (the method, a dependency, what the program does), when a step fails for a reason that is not understood, and before
the publication.

It lasts hours: after each step, put in the notes the step done, its commit and its result, to resume from there.

## 0. Prerequisites

- No ticket under way: no `WIP`, here or on GitHub; nothing uncommitted; `main` the same on both sides.
- The CI of the last commit of `main` is green. If it still runs, wait for it.
- Nothing left in the list "before the next release" of the notes. Read it to the author if it is not empty.
- No other heavy work on the computer, and room on the disk.

Then create `WIP` from `main`. All the steps up to 5 work there, one commit for each that changes something.

## 1 to 5. The version

1. **`/optimize`**. If nothing that costs time has changed since the last loop, one profile that shows it is enough.
2. **`/check-maps`**, on an airport drawn at random.
3. **`/code-review`** of all that changed since the last version published, the steps 1 and 2 included; of the whole of `src/` for the first
   one. Each remark is verified, then treated or set aside with its reason. It stands for the review by a subagent of `CLAUDE.md`.
4. **`/check-docs`**. After the steps that change the code, so that it reads the final one.
5. **`/mutation-testing`**, last, since any change of the code after it would have to be tested again. Then the checks of `CLAUDE.md`, and
   `cargo deny check`.

A step that changes the code sends back to those before it only for what it touches: the page that must keep its bytes, the place
of the map that is corrected, the document that tells it.

## 6. The number, the notes, the commit

Look at every change since the last version (`git log`, `git diff`), and draw the number from it, by semver:

| Number | When |
|---|---|
| major | a command that worked stops working or means something else: option removed or renamed, default changed, columns of the passes |
| minor | something new, or levels that move, even by a bug fix |
| patch | a fix, with the same levels |

Whether the levels move is measured, not guessed: the reference map of Munich against that of the last version.

Write the notes of the version for those who use the program: first what moves the levels, and by how much; then what is new; then
what is corrected. Commit the number (`Cargo.toml`, `Cargo.lock`) and what the README says of the version; then close `WIP` by the
sequence of `CLAUDE.md`, and move `mutation-baseline`.

## 7. The pipeline

`gh workflow run release.yml --ref main` starts it, and nothing else does. It checks `main` on Linux and on Windows, then builds
the programs for both, 64 bits, with their checksums and the licences of what they contain, in a draft release that only the
author sees. Wait until it is green. Red, correct it and begin again from the step that the correction touches: a new run
replaces the draft. Then put the notes of the version in the draft (`gh release edit <tag> --notes-file <file>`).

## 8. Try these very programs

Not a program built here: the files of the draft, their checksums verified. `--version` gives the number chosen in step 6, the same
as that of the tag.

- From an empty folder, with a real download: one day at the airport of step 2 (some 8 GB). The page has the same bytes as that of a
  program built here from the same commit.
- On Windows, on the author's laptop: the same map, the same bytes. If it cannot be reached, ask the author.

## 9. Publish

Show the author the number with its reason, the notes, what was tried and what was not, what stays doubtful. **Publish only after
their yes**, given for this version: `gh release edit <tag> --draft=false`, which puts the tag on the commit built. Then check that
the files can be downloaded and that the tag is on the right commit.

A published version is never replaced nor its tag moved: a mistake is corrected by a new version.

Then delete the folders of the trials of step 8, on both computers, without asking: they hold only what was downloaded for it.
