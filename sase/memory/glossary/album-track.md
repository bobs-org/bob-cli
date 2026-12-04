---
aliases:
  - track
  - track file
  - Track Card
---

# Album Track

An Album Track is a stored, Bob-owned, read-only Markdown page at
`<album>/tracks/<field>/<key>.md`. Its exact path identifies it: `<album>` is a root
album, `<field>` is an enabled Choices field, and `<key>` is the declared choice key,
not its label. A top-level `tracks:` key selects every Choices field by default, none
with `false`, or the named eligible fields with a list. Every declared value gets a
page, including empty values. Other field kinds never make tracks.

Each page gathers matching records in the album's walk order. Every record has one H2,
a muted meta line whose link opens the record, the featured claim, and its body with
headings demoted one level and generated chrome removed. `type: "[[track]]"` and
`album:` identify the page; it has no `parent`, and links resolve only at its exact
canonical path.

`bob albums sync` is the only writer. Nightly work, plugin frontmatter auto-sync, an
explicit sync, or opening a stale or missing track can request that writer. Capture
and `bob records` never write tracks. A hand-edited page is reported and never
overwritten; delete it to regenerate it. In Obsidian, the Track Card frames the page,
and `]n` / `]N` walk its track ring.

An Album Track is not a record note, index group, `.base` view, Pomodoro trackedness,
or a music track. See [[album-note]], [[record-note]], [[property-card]], and
[[link-walk]].
