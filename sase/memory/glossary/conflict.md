---
keyword: Conflict
aliases:
  - sync conflict
  - set-aside change
  - set aside
---

One change that somebody made, that is not in the vault, and that nobody has decided about.
Vault sync **sets a change aside** when two machines changed the same thing in different ways.
It also opens a conflict when a linked task vanished, when a note was overwritten with another
note's text, or when a change from the [[note-queue]] could not be made (a **held change**).
It is one task, edit, deletion, or file, not a whole note.

A conflict stays open until Bryan answers it, in the [[conflict-card]] or with
`bob conflicts resolve`, or until the change itself is in the vault again. While one is open,
Obsidian and Bob Mac Capture show it in red. A removed task that nothing links to is not a
conflict; it waits under **Recently removed** for 14 days. Not a hotkey conflict, and not a
stopped sync, which has its own alarm. See `docs/conflicts.md` and
[[decisions:conflicts-stay-lit-until-answered]].
