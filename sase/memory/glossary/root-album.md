---
keyword: Root Album
aliases:
  - root album
---

An [[album-note]] whose `parent` is the exact vault root (see [[root-card]]),
used for collections whose records span multiple life areas (such as `podcasts` and
`question`). An album may parent the vault root if and only if its schema declares exactly
one of two required, scalar fields: `area` (`values: area`), so every [[record-note]]
links to one existing non-inbox [[area-note]], or `root` (`values: root`), so every record
links to an area or a project that is its own [[root-parent]].

The [[root-card]] lists a root album in its derived Branches [[cabinet]], never in a stored
vault-root catalog. Each [[area-card]] whose area has at least one matching record (a
`root` record counts under the nearest area at or above its root) paints a slice row in its Albums cabinet at render time — marked with a `🌳 <STEM>` badge (the configured vault-root stem in uppercase, while keeping `data-album-slice="root"`)
and showing the area's count alongside the album total — without writing rows into
area notes. When `walk_by` is omitted, `[n` / `]n` group records by that field: by `area`
in area-tree order, or by `root` in root order (`walk_by: false` opts out to title
order). A root album is neither a task home nor a [[root-parent]]. See
[[decisions:vault-root-file-is-configured]],
[[decisions:root-albums-hang-from-vault-root]],
[[decisions:question-answers-file-under-their-root]], and `docs/records.md`.
