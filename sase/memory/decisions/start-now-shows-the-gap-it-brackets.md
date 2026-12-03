---
keyword: Start Now Shows The Gap It Brackets
summary:
  While a gap is open, the day ribbon shows exactly how much Gap Time a bare
  = started right now would add, computed by bob with the start writer's own
  resolution.
metadata:
  status: accepted
---

**Applies to.** bob-cli `capture-pomodoros --tasks` and Bob Mac Capture's idle
agenda.

**Claim.** While a gap is open, the ribbon answers what a bare `=` started
right now would cost: bob's additive, today-only, open-gap-only
`day_span.start_now` step table. Each step is one window of wall minutes in
which a bare `=` would write the same `start`, computed with the start
writer's own resolution (`compute_pomodoro_start_range` ceil plus the
unnamed-start MEET join in [[decisions:bare-start-fits-before-next-event]]),
then evaluated by the Gap Time engine in
[[decisions:gap-time-is-read-from-the-ledger]] over the day's rows plus one
hypothetical open session at that start. Steps run from the `as_of` minute to
the earlier of `as_of` + 60 minutes and 23:59, in order. The client selects
the first step whose `through` is at or past its live wall minute — selection
by clock, never computation — and falls back to the open-gap text when no
step applies or the selected step refuses. The ribbon itself is a channel:
sessions fill a recessed track, unfilled channel reads as gap length, and the
hero line makes settled Gap Time beside coverage the clearest number.

**Why.** The live open-gap count is not the answer: a bare `=` starts at the
next 5-minute mark, so the bracketed gap can be up to 4 minutes longer than
the live count, or shorter when the start joins a MEET in progress. Only bob,
which owns both the writer and the engine, can say which.

Rejected alternatives: showing the live open-gap number as the cost, or a
Swift-side estimate of the ceil rule.

**Cost.** At most 13 resolver and `compute()` calls over the already-parsed
rows on the agenda lane, which is not a keystroke lane; no new vault reads or
refresh triggers. Clients keep the older-bob fallback.

**Reopens when.** Start resolution rules change, or the fixed eye-line layout
can no longer fit the hero line.

Evidence: epic `bob-cli-tr`, plan `plan:202612/capture_gap_ribbon.md`, and
`docs/gap-time.md`.

[[decisions:gap-time-is-read-from-the-ledger]]
[[decisions:mac-capture-is-a-thin-client]]
[[decisions:bare-start-fits-before-next-event]]
[[decisions:idle-capture-shows-day-ribbon]]
