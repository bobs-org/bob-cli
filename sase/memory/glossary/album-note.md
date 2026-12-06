---
keyword: Album Note
---

A root-level Bob vault Markdown note with frontmatter `type: "[[album]]"` that owns
one record-note schema and its record folder. The note stem is the folder name and the
capture route. Its `parent` names an area or project, and its `summary` describes the
collection. The nested `record:` mapping defines the record noun, label, date policy,
and ordered fields. A choice may include a short plain-text description beside its
label and parent; every field carries a one-sentence description of what belongs in it
and how to decide it, required when bob adds a field and warned when missing. Missing
descriptions on existing choices and fields warn without damaging the album, while new
choices and fields require an explicit description or null. See
[[decisions:album-choices-carry-descriptions]] and
[[decisions:album-fields-carry-descriptions]]. `bob albums sync` maintains the
generated index and the owner's machine-owned `## Albums` catalog. Albums are not
notebooks, task types, task homes, or root parents: parent and type walks pass through
them to the area or project above.
Record notes are created and updated with `bob records new|update` or capture. See
`docs/records.md`.
