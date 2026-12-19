---
keyword: Root Album
aliases:
  - root album
---

An [[album-note]] whose `parent` is the exact vault root (`root.md`, `parent: "[[root]]"`),
used for collections whose records span multiple life areas (such as `podcasts` and
`question`). An album may parent `[[root]]` if and only if its schema declares a
required, scalar `area` field of kind `values: area`, so every [[record-note]] links
to one existing non-inbox [[area-note]].

The Root Card lists a root album in its derived Branches [[cabinet]], never in a stored
`root.md` catalog. Each [[area-card]] whose area has at least one matching record
paints a slice row in its Albums cabinet at render time — marked with a `ROOT` badge
and showing the area's count alongside the album total — without writing rows into
area notes. When `walk_by` is omitted, `[n` / `]n` group records by `area` in
area-tree order (`walk_by: false` opts out to title order). A root album is neither a
task home nor a [[root-parent]]. See [[decisions:root-albums-hang-from-vault-root]]
and `docs/records.md`.
