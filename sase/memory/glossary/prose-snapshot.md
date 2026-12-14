---
origin: requested
scope: project
keyword: Prose Snapshot
aliases:
  - prose version
  - reading copy
---

A chosen, write-once copy of a [[prose-note]]'s exact text, kept under
`.bob/prose-snapshots/` by `bob prose snapshot NOTE -w` or `gs` on the [[prose-card]]. It
may also have a **reading copy**: a PDF [[reference-note]] with a reading task, printed
from the kept text. **Markdown only** keeps the text with no PDF, reference, or task.

`vN` is the version's place in the note's history, worked out on each read and never
stored; the folder name is its stable id. A reading copy printed before the text was kept
still takes a place, marked `text not kept`, until `bob prose snapshot NOTE -r` finds its
exact bytes in git. Keeping a version never changes the note.

Not a git commit, not the reference note a reading copy files, and not the `source.md`
saved beside one. See [[decisions:prose-snapshots-are-archive-first]] and `docs/prose.md`
"Snapshots".
