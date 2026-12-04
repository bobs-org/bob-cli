---
metadata:
  status: accepted
summary: "Stored, Bob-owned, read-only album projections have one writer: bob albums sync."
---

# Album Tracks Are Stored Projections

*Accepted · project*

**Applies to.** bob-cli albums, bob-plugins, and the Bob vault.

**Claim.** Album Tracks are stored, Bob-owned, read-only projections. `bob albums sync`
is their one writer; capture and `bob records` never write them. Plugins frame the
stored pages in Obsidian and request lazy refresh through the CLI.

**Why.** The stored page is already a clean document in Source mode, GitHub, and PDF,
and ordinary note tools can open it on day one. One writer gives the projection exact,
portable bytes and lets Bob guard edits and deletions. Rejected alternatives:

- **Render-time hydration.** Needs a two-plane design and makes the page depend on the
  plugin being mounted.
- **Membership-callout-only files.** Leaves the record bodies scattered instead of
  making one readable chapter.
- **Native embeds.** Does not provide the same portable, clean document.
- **CLI- or PDF-only output.** Does not provide a normal navigable vault page.
- **Dataview or Bases.** Moves the projection contract to a separate query layer.
- **Writing tracks in capture.** Breaks the single-writer rule and capture latency
  budgets.

**Cost.** The vault stores duplicated record bytes, scanners must exclude the generated
pages, and a stale window exists between a source edit and the next lazy refresh.

**Reopens when.** Write-back editing is wanted; track volume passes about 5 MB; or
search duplication proves intolerable after the Excluded-files setting is applied.

**Evidence.** `plan:202612/album_tracks.md`; bob-cli `410ab898` (track sync and
reporting); bob-plugins `70f4eb10`, `426ff11b`, and `c553787a` (Track Card, edit and
refresh UX, and entry points).
