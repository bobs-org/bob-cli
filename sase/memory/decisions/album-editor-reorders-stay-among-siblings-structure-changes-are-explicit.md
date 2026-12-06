---
summary: "Reordering stays within sibling groups; changing a parent is explicit."
aliases:
  - album editor sibling reordering
  - explicit subtrack structure changes
---

# Album Editor Reorders Stay Among Siblings; Structure Changes Are Explicit

*Accepted · project*

**Applies to.** bob-plugins album Schema Card.

**Claim.** Reorder gestures move a choice only within its current sibling
group. Changing its parent or nesting and lifting it use separate, explicit
structure gestures that name the destination before preview and save.

**Why.** Sibling order is a local choice-order change. A structure change can
move track pages and break hand-written links, so its destination and bob's
page consequence need to be visible before saving. Rejected: allowing a plain
reorder or vertical drag to change the parent implicitly, or interpreting an
ambiguous cross-group drop as a structure change.

**Cost.** Authors use an additional gesture to change structure and review
the preview before saving.

**Reopens when.** A future gesture can communicate the destination as clearly
while preserving the preview, or Bryan prefers faster structure changes over
explicit intent.

**Evidence.** `research:202612/subtrack_outline_editing/subtrack_outline_editing__final.md`;
`plan:202612/subtrack_schema_card.md`; bob-plugins `55df8bf8` (sibling-aware
arrangement), `792706e2` (nested outline), and `faf4b1a6` (keyboard-first
Parent picker).
