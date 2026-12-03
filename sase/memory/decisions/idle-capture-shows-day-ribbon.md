---
keyword: Idle Capture Shows The Day Ribbon
summary: The empty capture panel paints Bob's live day ribbon from the agenda result.
metadata:
  status: superseded-in-part
  superseded_by: decisions:start-now-shows-the-gap-it-brackets
---

**Applies to.** bob-cli `capture-pomodoros --tasks` and Bob Mac Capture's idle
agenda.

**Claim.** The idle agenda includes Bob's current `day_span`; the panel paints
one day ribbon beneath its title with session beads, bare gap thread, the now
tick, tracked/span totals, and the live open-gap hint. Bob supplies the
intervals and totals. The app may advance the live edge to now, but does not
read the vault or recompute spans and gaps. The row is read-only and folds
within the existing fixed eye-line budget.

**Why.** The ribbon makes the uncovered part of today visible at the same
instant as the agenda, while keeping all ledger interpretation in bob.

Rejected alternatives: a Swift-side ledger parser, actionable ribbon segments,
or a separate vault-reading refresh lane.

**Cost.** The panel must support older bob output without `day_span` and keep
its existing fit budget as the row updates.

**Reopens when.** Bob moves interval interpretation to clients or the fixed
eye-line layout can no longer fit the row.

Evidence: epic `bob-cli-s8`, plan `plan:202611/gap_time.md`, and the landed
capture agenda and Mac day-ribbon implementation.

Superseded in part: the bead-on-thread ribbon shape and the live open-gap
hint as the cost answer are retired by
[[decisions:start-now-shows-the-gap-it-brackets]], which paints the channel
ribbon with its hero line and start-now projection. The thin-client rule —
bob supplies the intervals and totals, the app only advances the live edge —
stands.
