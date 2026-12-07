---
title: Gap Notes Are Pin-Keyed Annotations
summary: Gap Notes store pin+phrase annotations, joined to ledger gaps at read time.
metadata:
  status: superseded-in-part
  superseded_by:
  - decisions:gap-notes-follow-their-stretch
  - decisions:empty-gap-bullets-track-unnoted-gaps
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and every Gap Note
reader or writer.

**Claim.** A Gap Note stores only a clock pin and phrase in the daily note's
sparse `## Gaps` section. Bob joins each pin to a gap at read time; the note
stores no range or duration. Covered pins stay where they are and remain
visible as covered. Notes never change span, tracked time, Gap Time, coverage,
or Worked. After a successful write, Bob may offer one optional card for an
unnoted settled back-gap or late-close tail at or above the prompt threshold.
Skipping writes nothing. See [[decisions:gap-time-is-read-from-the-ledger]].

Covered pins now follow their stretch (see [[decisions:gap-notes-follow-their-stretch]]).

**Why.** A pin follows the gap through ledger renumbering, a growing open tail,
and later fills, while the read-time join preserves one ledger-derived measure
for every consumer. Asking after the write means the note describes the
resulting ledger state and a skipped card cannot block the original action.

**Rejected.** Stored ranges; generated phrase catalogs; Pomodoro child bullets;
frontmatter maps; `.bob/` journals; close-only prompting; pre-write cards;
prompting on every gap; and 🤷 bullets.

**Cost.** Readers need the ledger to resolve each pin, and a covered note stays
attached to its original clock pin instead of moving to a different gap.

**Reopens when.** The daily ledger can no longer identify a gap by its clock
pin, or Bryan chooses to make Gap Notes alter time measures or prompting
behavior.

Evidence: `plan:202612/gap_notes.md`,
`research:202612/gap_notes/gap_notes.md`, and the landed Gap Notes contract,
conformance vectors, and cross-surface implementations.

The sparse section may also hold Bob-owned empty bullets for unnoted gaps; see [[decisions:empty-gap-bullets-track-unnoted-gaps]].
