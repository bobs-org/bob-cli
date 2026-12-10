---
keyword: Root Note
---

An [[area-note]] at any depth (the inboxes included), or a [[project-note]] that
reports for itself: one marked `root: true`, a [[top-level-project]], or an orphan
project with nothing above it. These are the homes Bob reports by. Every root note is
its own [[root-parent]]. Being a root note is a role derived from the note tree at read
time and never stored; only `root: true` is authored. Area and project notes split
exactly into root notes and [[leaf-project]]s, and a `root` [[route-scope]] (`@5`)
lists the open ones. Not `root.md`, the vault root (see [[root-card]]); not a file in
the vault-root directory (a "vault-root file"); not the note a task's `[root:: NOTE]`
override names; and not only the projects that wear the ROOT pill.
