---
title: Album Subtracks Nest By Choice Parent
summary: Choice parents define one recursive outline shared by tracks, record order, indexes, and PDF editions.
---

# Album Subtracks Nest By Choice Parent

*Accepted · project*

**Applies to.** bob-cli album tracks, record walks, `[!records]` indexes, and
PDF editions; bob-plugins track navigation and cards; Bob vault album schemas.

**Claim.** A choice in a single-value Choices field may name another choice in
that field as its `parent`, recursively. The choice key remains identity.
Subtrack pages live under their ancestor keys, parent tracks read as chapters
with their own records before nested child sections, and the record walk, index,
and PDF edition follow the same outline pre-order. `[n` / `]n` walk siblings
under one parent, wrapping; `↑` climbs to the parent. Invalid outlines hold
that field's tracks. Flat choices retain their existing paths and output.

**Why.** The outline gives a single structure to choice navigation, record
ordering, track paths, nested chapter pages, indexes, and PDF editions. It makes
the SASE zettel's stated sub-sections actual children of their abstraction
section. Rejected alternatives were flat sibling choices, which leave the
relationship only in prose, and separate trees for tracks and indexes, which
can disagree.

**Cost.** Reparenting moves generated pages and can break hand-written links;
all hosts must understand the additive schema before nested parents are
written; readers and renderers must preserve direct membership as well as
inclusive descendant membership.

**Reopens when.** A real use case needs list-valued nesting, or users prefer
flat choices with prose-only relationships after using nested tracks.

**Evidence.** `plan:202612/album_subtracks.md`; bob-cli `475d3ca2` (canonical
choice outline); bob-cli `00cf41b1` (outline order and nested index).
