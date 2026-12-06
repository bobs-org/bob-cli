---
summary: Album choices carry definitions; missing legacy descriptions remain warnings.
metadata:
  status: superseded-in-part
  superseded_by: decisions:album-fields-carry-descriptions
---

# Album Choices Carry Descriptions

*Accepted · project*

**Applies to.** bob-cli album schemas, bob-plugins, Bob Mac Capture, and the Bob vault.

**Claim.** Every new album choice carries one short plain-text description that says
what qualifies and how it differs from nearby choices. Missing descriptions on legacy
choices are warnings: they never damage an album, block sync, or refuse capture.
Descriptions are metadata, so matching and lifecycle behaviour remain based on the
choice key and label. An optional field description explains how to choose; it does
not replace the choice descriptions. A new choice explicitly opts out only with
description: null, preserving undo for undescribed legacy choices. For TV status,
Watched means the run we set out to watch is done; one season counts, and Watching
means the run is partway.

**Why.** Bare labels leave nearby categories ambiguous at the point of capture and
classification. A short membership test with a boundary gives people and agents a
consistent basis for choosing. A warning keeps legacy gaps visible without turning a
copy defect into a damaged schema. Rejected alternatives:

- **Descriptions optional with no finding.** The existing ambiguity would persist.
- **Missing descriptions as errors.** That would damage indexing and could stop sync
  or capture for a cosmetic gap.
- **Putting descriptions in labels.** It makes labels harder to scan and requires
  every reader to split display text from the stored key.
- **Descriptions changing behaviour.** Prose is explanatory metadata, not a new
  lifecycle or matching rule.

**Cost.** Album schemas grow, authors write a sentence for each new choice, and every
host must understand descriptions before the first vault write. The warning remains
until legacy copy is backfilled.

**Reopens when.** The descriptions fail to improve classification, make common
authoring too burdensome, or require a different boundary rule across the supported
surfaces.

**Evidence.** `plan:202612/album_choice_descriptions.md`;
`research:202612/described_album_choices/described_album_choices__final.md`;
bob-cli `3f839e72` (reader warnings), `0e2ad1c6` (description updates),
`57511400` (stored projections), and `d6c9cb37` (new-choice requirement).

The optional field-description rule is retired; see
[[decisions:album-fields-carry-descriptions]].
