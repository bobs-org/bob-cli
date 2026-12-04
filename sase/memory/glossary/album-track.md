---
aliases:
  - track
  - track file
---

# Album Track

An Album Track is a stored, Bob-owned, read-only Markdown page at
`<album>/tracks/<field>/<key>.md`. Its exact path identifies it: `<album>` is a root
album's filename without `.md`, `<field>` is an enabled Choices field's key, and
`<key>` is the declared choice key, not its label. The album's top-level `tracks:`
key selects all Choices fields when absent or `true`, none with `false`, or the
named eligible fields with a list. Each path-safe choice gets a page, even when
no record matches it. Other field kinds never make tracks.

Each page gathers matching records in the album's walk order. Every record has one H2,
a meta line whose link opens the source record, an optional featured text field,
and its body with headings nested below that H2 and generated chrome removed.
`type: "[[track]]"` and `album:` identify the page, and `parent` links to its
album, like a record's.
Bob's CLI resolves track links by their full vault-relative path.

`bob albums sync` generates and refreshes tracks. Nightly work, plugin frontmatter
auto-sync, an explicit sync, or opening a track reported as stale or missing can
request that writer. Capture and `bob records` never generate tracks. A page
reported as `edited` is left intact; preserve wanted edits in the source records,
delete the track, then sync to regenerate it. In Obsidian, a [[track-card]] frames
the page. `[n` / `]n` step between choices of the same field; `[N` / `]N` jump to
the first choice of the previous or next tracked field.

An Album Track is not a record note, index group, `.base` view, Pomodoro trackedness,
or a music track. See [[album-note]], [[record-note]], [[property-card]],
[[track-card]], and [[link-walk]].
