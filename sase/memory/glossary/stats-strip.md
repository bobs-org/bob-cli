---
keyword: Stats Strip
aliases:
  - "period strip"
  - "week strip"
  - "quarter strip"
  - "year strip"
---

The read-only Stats summary that heads a [[period-note]] or a daily note, or appears
wherever a `bob-stats-strip` fence embeds one, for exactly one period: a day, an ISO
week, a 13- or 14-week quarter, an ISO year, or all time.

Every member has the same tiers, all painted from bob's values:

- six facts (Worked, Reviewed, Done, Created, Review closed, Gaps), totalled over the
  period and marked `so far` while it is open. Each numeric fact sits over a quiet
  `typical` line: the median of the same-kind periods just before it, marked ▲/▼/=
  only once the period has closed;
- on periods, a [[root-parent]] chart (the top N, `N more`, and hatched unattributed
  time) and a [[task-type]] chart (configured types, hatched untyped time) on one
  child-period axis; a column opens its child's note;
- a period-only Both/Roots/Types switch with its own memory, independent of the
  [[day-strip]] controls.

The Gaps fact reports Gap Time alongside tracked-time coverage. On weekly
strips, a When chart weaves the seven daily spans and gaps; longer periods show
tracked time over each child span. These values include both clocks and count
overlapping sessions once. Worked still counts closed on-clock [[pomodoro]]s,
and [[off-clock-pomodoro]] time stays outside Worked while occupying its span.

The [[day-strip]] is the day member: it keeps its two lanes, has no parts row, and
mounts itself in `bob-plan`. Facts and lanes open the [[stats-dash]] with the period
pinned. bob owns every value, and the strip never writes the note.

Not the parts table (`bob-period-parts`), the [[stats-dash]], `bob stats` terminal
output, or the [[morning-gtd-review-footer]].

A [[bank-badge]] follows each Stats Strip for the same period.

On periods, the Bank Period Charts header can also show that period's [[bank-closing]]
balance.
