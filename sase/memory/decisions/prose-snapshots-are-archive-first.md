---
keyword: Prose Snapshots Are Archive-First
summary:
  A version's exact text is kept write-once under .bob before anything is printed;
  reading copies are optional and printed from the kept text, and bob writes nothing
  into the note.
metadata:
  status: accepted
  decided: 2026-12-13
---

# Prose Snapshots Are Archive-First

*Accepted · project*

**Applies to.** `bob prose snapshot`, `snapshots`, and `diff`; `bob ref create` on a
[[glossary:prose-note]]; and the Snapshot sheet, Snapshots cabinet, and version sheet.

**Claim.** A [[glossary:prose-snapshot]] is the note's exact bytes, kept write-once in
`.bob/prose-snapshots/` before anything is printed. A reading copy is optional and is
printed from the kept text, never from the live note. `bob ref create` on a prose note
keeps its text first too. Versions, their `vN`, and the link to a reading copy are worked
out on each read from the kept files and the text hash a reference already stores. Bob
writes nothing into the note.

**Why.** Three proofreading PDFs of one post collected 27 comments, and the text they were
written against survived only in git. Text kept first outlives a failed render, and typing
during a render can't make the PDF and the saved text disagree. Rejected: copying the text
after `ref create`, which can differ from what was printed; a visible folder, where
Obsidian's "always update links" would edit old copies; archives named like references,
which tie a version to a file that can be renamed or deleted; a stored catalog, which can
drift and conflicts between hosts; and references without a task, which `bob ref` reports
as defects.

**Cost.** Versions add up, because nothing prunes them. Finding reading copies reads every
reference header on each prose plan (about 12 ms for 1,540 notes). Old versions open only
in a read-only sheet on the desktop, and there is no restore.

**Reopens when.** Reading old versions in a split pane or on mobile turns out to matter.

Extends [[decisions:reference-sources-are-preserved-write-once]] and follows
[[decisions:prose-notes-are-owned-prose]].

Evidence: `plan:202612/prose_snapshots.md`;
`research:202612/prose_snapshot_editions/prose_snapshot_editions__final.md`; epic
`bob-cli-xt` commits bob-cli `6f7fe2130` (history), `2d8f27eb1` (keeping text),
`2fc8f182c` (recovery), and `f3f35b3eb` (printing from kept text), and bob-plugins
`d61306de` (Snapshot sheet); vault commit `14d9fe5d9` (the post's recovered versions);
`docs/prose.md` "Snapshots".
