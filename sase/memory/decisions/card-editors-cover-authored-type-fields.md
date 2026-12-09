---
keyword: Card Editors Cover Authored Type-Specific Fields
aliases:
  - card editors cover authored type fields
  - property-card equals editor coverage
  - authored type-field coverage
summary:
  "Every authored type-specific key of a property-card species is edited from
  that species' `=` editor through a typed bob op; derived, identity, and
  migration keys stay read-only; a new key ships with its editor or a filed
  deferral. Enforced by the coverage parity test."
metadata:
  status: accepted
  decided: 2026-12-09
---

# Card Editors Cover Authored Type-Specific Fields

*Accepted · project*

**Applies to.** bob-cli, bob-plugins, and the Bob vault's [[glossary:property-card]]
species, including the untyped path-canonical hubs `bank.md` and `root.md`.

**Claim.** Every authored type-specific key of a property-card species — top-level
or nested (album field and choice attributes included) — is edited from that
species' `=` editor through a typed bob op with validation, preview, and exact
inverse; chips and gestures the editor owns count. Controls render only where bob
accepts the setting (kind- and capability-gated). Derived, identity, and
migration keys appear read-only with their owner and route, never as in-place
YAML edits. A new authored key ships with its editor control in the same epic,
or ships YAML-first only with a filed task bead and a read-only "not yet
editable here" row. Generic keys (`created`, `tags`, `aliases`, `template`) stay
on `+`. Enforced by the coverage parity test.

**Why.** Five of the last seven album keys shipped YAML-only. Hand-edited YAML
skips preview, inverse ops, and track or walk replanning, and an older bob
rejects unknown keys and holds the album. `numbered` was the latest omission:
the writer and `album_track_numbers_v1` already existed, and the vault used the
flag, while the Album Schema Card only painted it. A kind-gating bug rendered
Minimum/Maximum on every field kind even though bob accepts bounds only on
Number fields. The literal "every field" wording would also demand writers for
derived projections, identity keys, and migration-gated storage.

Rejected alternatives:

- **The literal "every field" rule.** Builds writers that fight owners of
  derived tracks, projected parents, and migration keys
  ([[decisions:album-tracks-are-stored-projections]],
  [[decisions:reference-parent-is-projected-eagerly]]).
- **A rule in prose alone.** It did not prevent the `numbered` omission.
- **An unconditional co-ship rule with no valve.** Adds 10–30% to every
  schema-key epic and blocks YAML-first features that still need a typed op.
- **A runtime coverage-inventory JSON.** A new protocol for a check that
  belongs at test time.
- **A universal schema-to-form framework.** Replaces per-species editors with
  a layer the cards do not share.

**Cost.** YAML-first keys can still land when a task bead and a read-only row
cover them, so coverage can lag until the follow-up epic ships the op. The
parity table, plugin kind and capability gates, and bob's validators must stay
in lockstep. Existing Deferred album keys stay grandfathered until their ops
land.

**Reopens when.** a Derived, Identity, or Migration key needs a typed in-place
editor; the deferral valve is used without a filed bead and a read-only row; or
a shared schema-to-form layer replaces per-species `=` editors.

**Evidence.** `research:202612/property_card_editor_completeness/property_card_editor_completeness__final.md`
(BUILD, narrowed; R1–R6; rejected alternatives); `plan:202612/property_card_editor_completeness.md`;
epic `bob-cli-w4`. bob-plugins `4690a5e1` (kind gating) and `0d01a738` (numbered
toggle); bob-cli `965e61c3` (coverage parity test) and `e19d7dcb` (Schema Card
as the primary numbered route).

Links [[decisions:decision-rules-are-read-at-planning-time]] (this record binds
at planning time), [[decisions:vault-root-is-path-canonical]] and
[[decisions:bank-hub-is-path-canonical-never-area]] (untyped hubs in scope).
