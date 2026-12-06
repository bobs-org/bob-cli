---
aliases:
  - track
  - track file
---

# Album Track

An Album Track is a stored, Bob-owned, read-only Markdown page at
`<album>/tracks/<field>/<ancestors…>/<key>.md`. Its exact path identifies it:
`<album>` is a root album's filename without `.md`, `<field>` is an enabled Choices
field's key, and each remaining segment is a declared choice key, not its label.
The album's top-level `tracks:` key selects all Choices fields when absent or
`true`, none with `false`, or the named eligible fields with a list. Each
path-safe choice gets a page, even when no record matches it. Other field kinds
never make tracks. A nested choice's `parent` links to its parent track; its
ancestor keys supply the intervening path segments.

Each page gathers records whose choice is that key or one of its descendants,
in outline pre-order. Every page reads as a chapter: its own records come first,
then each child track's records under a `↓ <Field>` section, recursively. Record
headings nest below their section heading and generated chrome is removed. When
a field has `numbered: true`, its section and record headings carry page-local
section numbers. A meta line links to each source record and an optional
featured text field may appear. `type: "[[track]]"` and `album:` identify the
page; a root track's `parent` links to its album.
Bob's CLI resolves track links by their full vault-relative path.

`bob albums sync` generates and refreshes tracks. Nightly work, plugin frontmatter
auto-sync, an explicit sync, or opening a track reported as stale or missing can
request that writer. Capture and `bob records` never generate tracks. A page
reported as `edited` is left intact; preserve wanted edits in the source records,
delete the track, then sync to regenerate it. In Obsidian, a [[track-card]] frames
the page. `[n` / `]n` step through the sibling choices under one parent, wrapping;
`↑` opens the parent track. `[N` / `]N` jump to the first choice of the previous
or next tracked field.

An Album Track is not a record note, index group, `.base` view, Pomodoro trackedness,
or a music track. See [[album-note]], [[album-subtrack]], [[record-note]],
[[property-card]], [[track-card]], and [[link-walk]].
