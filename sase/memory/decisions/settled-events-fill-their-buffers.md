---
keyword: Settled Events Fill Their Buffers
summary: Reconcile settles ended off-clock Event Tasks over their buffered spans.
metadata:
  status: accepted
---

**Applies to.** bob-cli reconcile and the day-span ledger.

**Claim.** Reconcile settles an ended off-clock Event Task that nobody started
as a closed off-clock session over its buffered span, not merely its meeting
span. The settled interval is trimmed to avoid overlap with an on-clock
session. The task is completed using the existing settlement behavior. This
lets travel and preparation buffers occupy the timeline and reduces Gap Time
without adding Worked minutes.

**Why.** The event occupies its buffered span, and Gap Time measures the full
interval already reserved for it. Leaving the buffer unoccupied would show a
phantom gap around a settled event.

Rejected alternatives: settling only the bold meeting span or changing the
existing off-clock task completion behavior.

**Cost.** The calendar is not proof of attendance; an event not cancelled
before it ends is still counted. Overlap trimming remains necessary.

**Reopens when.** Event attendance becomes knowable, or buffered intervals no
longer define the occupied event span.

Evidence: epic `bob-cli-s8`, plan `plan:202611/gap_time.md`, and the landed
reconcile buffer settlement behavior.
