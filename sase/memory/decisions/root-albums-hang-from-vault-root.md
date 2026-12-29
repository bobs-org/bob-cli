---
summary: >-
  A vault-root album parent requires a scalar area field; Area Cards paint
  slices at render time, and an omitted walk_by groups by area.
metadata:
  status: superseded-in-part
  superseded_by:
    - decisions:question-answers-file-under-their-root
    - decisions:vault-root-file-is-configured
---

# Root Albums Hang From The Vault Root

*Accepted · project*

**Applies to.** bob-cli albums, capture, and `bob albums list`;
bob-plugins Area Cards, Root Card Branches, and Record walk; Bob Mac
Capture area candidates; and the Bob vault.

**Claim.** `parent: "[[root]]"` on an album is a biconditional with a
required scalar `area` field of kind `values: area` (`list: false`, no
`default:`). The parent resolves only to exact `root.md`. Inbox notes are
not valid area values. `root.md` stores no `## Albums` catalog; the Root
Card lists the album in its derived Branches cabinet. Area notes keep only
structurally owned albums in stored `[!albums]` callouts. `bob albums list
-f json` emits per-area `slices[]`, and Area Cards paint `🌳 ROOT` slice
rows at render time whenever `slice.count > 0`, including areas with zero
owned albums. An omitted `walk_by` on a root album walks by `area` in
`AreaGraph` outline pre-order (`walk_by_origin: "root_default"`) without
writing `walk_by: area` to YAML; `walk_by: false` opts out to title order.
`tracks:` stays Choices-only.

**Why.** Parenting a cross-area collection under one life area (`[[dev]]`)
hides its records from the other areas and forces a hand-kept copy of the
area tree as a choices field. `parent: "[[root]]"` uses the same parent
tree as areas (`[[decisions:areas-hang-from-the-vault-root]]`,
`[[decisions:vault-root-is-path-canonical]]`) instead of a `root: true`
flag. Writing slice rows into area catalogs would churn owner notes on
ordinary record capture. Rejected alternatives:

- **A generic `values: link` area field under `[[dev]]`.** Offers
  non-areas, accepts missing targets, and still mis-owns the collection.
- **One album per area.** Splits the capture route and the `]n` walk.
- **A `root: true` flag.** Breaks the universal `parent:` tree and
  overloads project `root: true`.
- **Stored area-catalog rows for root-album slices.** Area notes go stale
  on every record create.
- **Stored Area Track pages in v1.** Duplicates records into
  `<album>/tracks/area/` before chapter-style reading pages are wanted.

**Cost.** Root albums cannot exist until every host understands
`values: area` and `parent: "[[root]]"`. Slice rows depend on a warm
`bob albums list` report. Relaxing `values: area` onto non-root albums is
later, additive work.

**Reopens when.** Non-root albums need `values: area`, chapter-style area
track pages are wanted, or a second vault makes `root.md` configurable.

**Evidence.** `plan:202612/choice_field_rules_and_root_albums.md`;
`research:202612/choice_field_rules_and_root_albums/choice_field_rules_and_root_albums__final.md`;
bob-cli `9893b7d5` (root identity and `values: area`) and `0a0445e6`
(automatic area walks, `slices[]`, `--area`, and host-currency probes).

Superseded in part: `area` is no longer the only choice. A root album has exactly one of a
required `area` or a required `root` field, and walks by that field; see
[[decisions:question-answers-file-under-their-root]].

Superseded in part: the vault-root album parent path (`root.md` /
`parent: "[[root]]"`) and the Area Card slice badge (`🌳 ROOT`) are no longer
hard-coded to `root`; `vault.root_file` names the exact top-level vault root
(default `root`, Bryan's `life`), and Area Cards render `🌳 <STEM>` (`🌳 LIFE`
for `life`) while keeping `data-album-slice="root"`. See
[[decisions:vault-root-file-is-configured]].
