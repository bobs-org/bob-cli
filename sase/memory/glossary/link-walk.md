---
keyword: Link Walk
aliases:
  - "n walk"
  - "links walk"
  - "sibling walk"
---

The `n` bracket walk between neighbouring notes: `[n` / `]n` step to the previous /
next note, `[N` / `]N` jump to the first note of the previous / next group, and
`[[` / `]]` and `[{` / `]}` repeat them while `n` is the selected family. One
resolver answers the keys, the repeats, the links panel of the [[walker-footer]],
and the card rail, so they always agree. An authored link on a nav line (a body
line holding only links) wins its role: `‹`/`›` or `prev`/`next` for steps, `«`/`»`
for groups. Otherwise Bob Ledger Tools derives the stop from the note itself and
writes nothing. Daily notes and [[period-note]]s walk the calendar, grouped by the
enclosing period; [[record-note]]s walk their album's ring, grouped by `walk_by`.
[[area-note]]s, [[project-note]]s, [[notebook]]s, and [[prose-note]]s walk their
siblings: notes of the same type with the same resolved `parent`, in the parent
catalog's order, wrapping, with open and closed projects in separate lanes. Their
groups are those parents, toured in outline order (each parent before its children,
children in cabinet order), so `]N` steps down the outline one family at a time.
The walk paints as the rail on the floor of the note's [[property-card]], below
every cabinet. Positions are places in a ring, never progress or review state;
nothing about a derived stop is stored, and derived stops open only existing notes
(missing days and periods keep their own create rules). Not the `]s` review walk,
the `]w` lane walk, the `]b` bank walk, a [[task-link]], or a [[task-relation]].
See `docs/reference/plugins/bob-navigation-hotkeys.md`.
