---
keyword: Conflict Card
aliases:
  - bob-conflicts
  - conflicts card
---

The Obsidian card of the `bob-conflicts` plugin that shows each open [[conflict]] and takes
the answer. `]c` opens it on the first conflict and `[c` on the last, from any note. Enter
makes the highlighted choice, `x` leaves the note as it is, `a` restores every safe one, `r`
shows Recently removed, and `u` takes the last answer back, also after the card has closed.
The red footer chip opens it too, and so does Bob Mac Capture through
`obsidian://bob-conflicts`.

The card draws what `bob conflicts -f json` reports and sends the answer back to Bob. It never
edits a note itself. Not a [[property-card]], and `]c` is not a walk. See
`docs/reference/plugins/bob-conflicts.md`.
