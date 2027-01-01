---
name: check-docs
description: "The full review of the documents of this repository: every statement is compared with the code, the tables and the stored results, then the whole is read as a newcomer would. Load it when the author asks to review the documentation, and before a release."
argument-hint: "[a document; by default, all of them]"
---

# The review of the documents

Target: $ARGUMENTS (if empty, all the documents)

All of them are `README.md`, `CLAUDE.md`, `docs/`, the README of each folder in `reference/`, the skills, the help of the program
(`src/cli.rs`) and the texts of the page (`src/page/`). `git ls-files '*.md'` gives the list: none is left out in silence.

## The rules

- **A statement is true when its source was read**, not when it sounds right: the code, a table, a stored result, a publication.
- **When a document and the code disagree, find which one is wrong** (`git log -S` tells when they parted). A bug of the code is told
  to the author before anything is corrected: it is not a matter of documents.
- **A figure that cannot be checked again is said to be so**, never confirmed: durations and levels whose results are kept nowhere.
- `docs/NOTE-FROM-COAUTHOR.md` is the author's own voice: remarks are told to them, the text is not touched.
- Correct what is wrong, unclear, missing or said twice. A sentence that is right and clear stays as it is.
- The sections of `docs/METHOD.md` keep their numbers: the code and the skills cite them.

## The review

1. Read the notes on the last review (memory), and what changed since: `git log --stat <last review>..` shows the code whose documents
   may have been forgotten.
2. **True**: document by document, check each statement. The constants, the thresholds and the units against the code; the options, their
   defaults and the examples of commands against `--help`; the counts against the tables; the results against the stored files.
3. **Whole**: what the program does, refuses or downloads and is told nowhere; what is told and no longer exists.
4. **Coherent**: the same thing has the same name and the same figure everywhere. Links, anchors and cited sections lead somewhere; try the
   links to other sites too, and tell those that could not be tried.
5. **Clear**: read once more from the start, as someone who knows neither aircraft noise nor the code. Is each word explained
   before it is used? Can the first map be made with the README alone?
6. **Sources**: every table and every choice says where it comes from: published, chosen by us or measured by us, and why.

## At the end

1. The checks of `CLAUDE.md` if a text of the program changed; the page in the browsers if one of its texts changed.
2. Tell the author, in plain words: the errors corrected, the most serious first; what was made clearer; what could not be checked. They
   read after it, and their remarks are treated.
3. Put in the notes the commit reviewed and what was not checked.
4. The ticket is closed only when the author asks.
