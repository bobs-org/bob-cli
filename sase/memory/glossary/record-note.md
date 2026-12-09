---
keyword: Record Note
---

A durable item in an [[album-note]]'s folder, with frontmatter `type: "[[record]]"`
and `parent` linking to its album. Its schema-defined fields hold facts about the item;
optional `## Notes` bullets hold observations, with dates when the album enables dated
notes. The album's generated index catalogs its record notes. Album sync maintains one
Bob-owned walk line on each record's first body line; the walk follows the album's title order, or with `walk_by` set, the field's choice groups in outline pre-order (declared order when the field has no parents), so `[n` / `]n` finish a group before entering the next and `[N` / `]N` jump between group heads; the position count is rendered live and never
stored. Capture can create or update one with `@album/` or `@album/<stem>`;
`bob records new|update` writes the same record-note format and `bob records check`
validates it. On record note text, `+stem` names a sibling record in the same album
and expands to a [[record-link]] (`[[<album>/<stem>|<Title>]]`); see
[[decisions:record-plus-names-a-sibling]]. Capture also accepts first-level
`- #Section` or `- #"Exact title"` groups with nested notes, resolving them to a
matching H2 or creating one; the hidden-note root `- #hide` stays distinct from a
quoted H2 named `hide`. See
[[decisions:record-section-bullets-select-record-h2s]]. Record notes are not
notebooks, references, or tasks. See `docs/records.md`.
