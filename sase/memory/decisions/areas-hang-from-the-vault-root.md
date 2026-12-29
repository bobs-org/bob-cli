---
keyword: Areas Hang From The Vault Root
aliases:
  - areas re-root
  - top-level areas parent root
summary:
  'The top-level areas take `parent: "[[root]]"`; the exact path root.md is the
  area-graph sentinel and hosts the bob-owned root `## Areas` catalog, and
  area.md is only the Area type note.'
metadata:
  status: superseded-in-part
  decided: 2026-12-03
  superseded_by: decisions:vault-root-file-is-configured
---

**Applies to.** bob-cli (area graph, `bob areas`, theme hue, breadcrumbs),
bob-plugins (areas data, JS area hues, tree walk, crumbs, the Root Card's
Areas cabinet), and the Bob vault. Bob Mac Capture renders the hues and
routes Bob reports unchanged.

**Claim.** The six top-level areas (`body`, `cash`, `dev`, `gtd`, `job`,
`love`) take `parent: "[[root]]"`. The note at the exact vault-relative path
`root.md`, never found by resolving `[[root]]`, is the area-graph sentinel
and hosts the bob-owned root `## Areas` catalog, which the Root Card's Areas
cabinet absorbs. `area.md` is only the Area type note. A top-level area is an
area note whose parent is the vault root, and that definition drives the
theme-hue area step. Being the sentinel does not make `root.md` an Area: it
stays untyped, parentless, and taskless, and the vault root never prints as
a crumb.

**Why.** `area.md` did two jobs, the type for `type: "[[area]]"` and the
place the area forest hung, which mixed what a note is with where it lives.
Rooting the areas at `root.md` reads the vault as root → life (areas), time
(periods), kinds (types); shortens chains (`dev → root` instead of
`dev → area → type → root`); lands Ctrl+- on a place instead of a type note;
and gives the Root Card its absorbed Areas cabinet. It was the research lead
and the planner's lean. Rejected alternatives:

- **Keep `area.md` as the sentinel.** Conflates the type with the place.
- **Mirror the catalog onto `root.md`.** Two surfaces for one catalog
  ([[decisions:cabinets-absorb-catalogs-at-render-time]]).
- **Give `root.md` the Area type.** Two owners and Area semantics for the
  terminus ([[decisions:vault-root-is-path-canonical]]).

**Cost.** One legacy train: while `root.md` exists, an exact `area.md`
parent still roots a top-level area, with a soft `area_parent_legacy_root`
warning, in Rust and the JS hue map. `bob areas list` JSON broke (`root.path`
is `root.md`; `area_root_ambiguous` retired) in a `!` commit. The vault edit
waited on a host gate (`bob-host-currency --probe areas-vault-root` plus the
`bob-areas-vault-root-v1` plugin marker on every host).

**Reopens when.** A second vault exists, or the root must become
configurable.

**Evidence.** `plan:202612/areas_reroot.md`;
`research:202612/root_card/root_card.md` ("The one real disagreement over
the Areas re-root", Phase D); bob-cli `ad296c2b`
(`feat(areas)!: root the area graph at the vault root root.md`); bob-plugins
`13e52c5` (bob-ledger-tools 1.187.0); vault commits `e8681995a` (re-parent)
and `1925645c3` (`areas: sync catalogs (1 notes)`).

Supersedes in part [[decisions:theme-hue-is-config-pin-exempt-area-hash]]
(its "(parent `[[area]]`)" definition of a top-level area). See
[[glossary:area-note]] and [[glossary:root-card]].

Superseded in part: the area-graph sentinel path and top-level area `parent`
target are no longer hard-coded to `root.md` and `"[[root]]"`; `vault.root_file`
names the exact top-level vault root (default `root`, Bryan's `life`). See
[[decisions:vault-root-file-is-configured]].
