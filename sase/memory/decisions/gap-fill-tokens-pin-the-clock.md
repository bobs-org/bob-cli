---
keyword: Gap Fill Tokens Pin The Clock
summary: Clock-pinned x= fill tokens identify a whole gap without renumbering.
metadata:
  status: superseded-in-part
  superseded_by: decisions:named-clock-pins-record-their-placeholder
---

**Applies to.** bob-cli capture's Pomodoro adjustment grammar and every Gap
Time fill hint.

**Claim.** A four-digit `x=` suffix is a clock pin. Bob emits a fill token for
each closed gap and live open gap; `x=~HHMM` pins the fill to that gap's start,
and an untyped fill covers the entire gap. A pin resolves against the same
day-span engine that powers the display. Off-clock fills require linking an
existing off-clock task, preserving the counted-links clock rule; there is no
task-free off-clock marker. Clock-pinned fills never consume planned
placeholders. The existing `~n` behavior remains unchanged.

**Why.** A clock pin stays meaningful when gap numbering changes and makes
filling one whole stretch a single gesture. Requiring an existing task keeps
off-clock attribution intact.

Rejected alternatives: an unstable ordinal-only fill, task-free off-clock
markers, or consuming planned placeholders.

**Cost.** Fill tokens are tied to the current ledger and day; Bob must resolve
them at execution time and refuse stale or invalid ranges safely.

**Reopens when.** The counted-links rule changes or Bob can no longer resolve
a clock pin against the displayed gap.

Evidence: epic `bob-cli-s8`, plan `plan:202611/gap_time.md`, and the landed
capture resolver and conformance vectors.

Superseded in part: named clock pins now record their same-named open placeholder; see [[decisions:named-clock-pins-record-their-placeholder]].
