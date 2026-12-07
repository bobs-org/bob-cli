---
keyword: Gap Time Is Read From The Ledger
summary: Bob computes span, tracked union, Gap Time, and coverage at read time.
metadata:
  status: superseded-in-part
  superseded_by:
  - decisions:empty-gap-bullets-track-unnoted-gaps
---

**Applies to.** bob-cli and every Gap Time renderer.

**Claim.** Bob computes a day's span from the first timed session's start to
the last timed session's end, on either clock. Tracked time is the union of
all timed session intervals, with overlaps counted once. Gap Time is span
minus tracked time; coverage is tracked time divided by span. A running
session counts through now. After the last session, the open gap is shown live
but is counted only once a later session brackets it; if the day ends first,
it is outside the span. A day without a timed session has no span and emits
missing values. Bob reads the ledger and writes no gap rows or counters.

**Why.** One ledger-derived measure keeps all renderers in agreement and makes
the value auditable from existing session records. Including off-clock
sessions records real time without inflating Worked.

Rejected alternatives: persist gap rows or counters, count an unbracketed
evening gap, treat no-session days as zero, or count overlapping sessions
twice.

**Cost.** Every consumer needs Bob's day-span result; clients may advance only
the live edge to now and may not recompute interval math.

**Reopens when.** Bryan chooses a different day envelope, or the ledger can no
longer represent timed sessions faithfully.

Evidence: epic `bob-cli-s8`, plan `plan:202611/gap_time.md`, and the landed
day-span implementation and conformance vectors.

The rule that Bob writes no gap rows is partly retired for pin-only empty bullets; see [[decisions:empty-gap-bullets-track-unnoted-gaps]].
