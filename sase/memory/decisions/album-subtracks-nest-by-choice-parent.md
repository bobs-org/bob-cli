---
title: Album Subtracks Nest By Choice Parent
summary: Choice parents define one recursive outline shared by tracks, record order, indexes, and PDF editions.
---

# Album Subtracks Nest By Choice Parent

*Accepted · project*

**Applies to.** bob-cli album tracks, record walks, `[!records]` indexes, and
PDF editions; bob-plugins track navigation and cards; Bob vault album schemas.

**Claim.** The parent lives on the choice: a single-value Choices entry may
name another choice of the same field (`key: {label, parent}`), recursively.
Folder-note paths keep the `<field>` segment
(`<album>/tracks/<field>/<ancestors…>/<key>.md`); the choice key remains
identity. Records keep their exact flat values, so reparenting edits no
record. Parent tracks render full chapters assembled from source records —
own records first, then each subtrack as a section one heading level deeper.
`[n` / `]n` walk sibling rings and `↑` climbs one level. Invalid outlines
hold that field's tracks. `bob albums sync` is the one writer.

**Why.** The outline gives a single structure to choice navigation, record
ordering, track paths, nested chapter pages, indexes, and PDF editions. It
makes the SASE zettel's stated sub-sections actual children of their
abstraction section. Rejected: flat subtrack paths, summary-only parents,
path-shaped keys, a second field, record-to-record parents, render-only
trees, and a top-level outline key (version-skew churn).

**Cost.** Reparents move files and break hand-written links; parents duplicate
descendant bytes; all hosts must understand the additive schema before nested
parents are written.

**Reopens when.** Link breakage bites (then use flat paths), list-field
outlines are wanted, or chapter write-back is wanted.

**Evidence.** `plan:202612/album_subtracks.md`, the album-subtrack-hierarchy
research report, and the landing commits (bob-cli `475d3ca2` outline,
`00cf41b1` nested pages, `25180b1d` chapter pages, `3bc5da90` walk and index
order).
