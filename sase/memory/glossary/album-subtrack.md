---
keyword: Album Subtrack
aliases:
  - subtrack
---

# Album Subtrack

A choice of a single-value Choices field that names another choice of the
same field as its `parent` (`key: {label, parent}`), and by extension the
[[album-track]] page that choice owns. Subtracks nest recursively: a subtrack
may itself parent further choices. The page lives at
`<album>/tracks/<field>/<ancestor keys…>/<key>.md`, keeping the `<field>`
segment, and is the same stored, Bob-owned, read-only species as any track —
`bob albums sync` is its only writer. Records keep their exact flat values
(`section: macros`, never a path), so reparenting a choice edits no record.

A parent track reads as a chapter: its own records come first, then each
subtrack's records under a `↓ <Field>` section one heading level deeper,
recursively. `↑` climbs exactly one level (`parent:` names the parent track,
the album for roots) while `[n` / `]n` walk the sibling choices under one
parent, wrapping; `[N` / `]N` still jump between tracked fields. An invalid
outline holds that field's tracks: nothing is created, moved, or deleted
until the outline parses.

On a numbered chapter page, its own records and then its sections share one
page-local counter: own records read `1.`, `2.`, … and the sections continue it.

An Album Subtrack is not a record, a sub-album, a nested record folder, an
index group, a list-field value, or a music subtrack. See [[album-track]],
[[album-note]], [[record-note]], [[track-card]], and [[link-walk]].
