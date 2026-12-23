---
keyword: Note Queue
aliases:
  - queued change
  - enrolled machine
---

Changes to notes that a server leaves for one other machine to make, so that two machines do
not edit one note at the same time. Hosts listed in `notes.servers` append them to
`.bob/note-queue/<host>.jsonl`. `bob vault-sync` on the **enrolled machine**, the Mac, makes
them in its next cycle. Dispatch anchors, claims, and refusals use it, and so does the
[[reference-task]] of a reference that a server files. Other server commands write directly.

Until a change is in its note, Bob's reads already include it and mark it `queued: true`. One
that cannot be made safely is held as a [[conflict]]. `bob vault-sync status` shows the
enrolled machine and what is on its way. Not the review queue, a queued agent, or a
reference PDF that waits in `xlib/`. See `docs/vault-git-sync.md` and
[[decisions:servers-queue-note-writes]].
