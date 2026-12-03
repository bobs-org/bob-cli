---
keyword: Gap Time
summary: The uncovered minutes inside a day's first-to-last timed Pomodoro span.
aliases:
  - untracked time
---

The minutes inside a day's **span** that no timed [[pomodoro]] covers. The span
runs from the first timed session's start to the last timed session's end,
including on-clock and [[off-clock-pomodoro]] sessions. **Tracked time** is the
union of those intervals, so overlaps count once. **Gap Time** is span minus
tracked time; **coverage** is tracked time divided by span. These are computed
from the ledger at read time; the values are never written. [[gap-note]] rows
annotate gaps without storing their geometry.

While a session runs, it counts as tracked through now. Between sessions, the
time after the last session is shown as a live open gap but enters the counted
Gap Time only after a later session brackets it. If the day ends first, that
open interval falls outside the span. A day with no timed session has no span
and its values are missing, not zero.

Gap Time is a neutral measure, not the existing Off-Clock meaning of
"untracked session." Off-clock time occupies the day timeline and shrinks a
gap without adding Worked time. The `x=` clock-pinned fill token can record a
whole gap; see [[decisions:gap-fill-tokens-pin-the-clock]] and
[[decisions:gap-time-is-read-from-the-ledger]].
