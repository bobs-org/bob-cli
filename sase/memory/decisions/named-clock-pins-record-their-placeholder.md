---
keyword: Named Clock Pins Record Their Placeholder
summary: Named clock pins reuse matching open untimed Pomodoro placeholders.
metadata:
  status: accepted
---
**Applies to.** bob-cli capture's named clock-pinned past Pomodoro members.

**Claim.** A named clock-pinned `x=NAME~HHMM` member records the open untimed
placeholder selected by that name, with its Task Links, close outcomes, and
carried continuation, just as `x=NAME~` does. It creates its own row only when
no open untimed placeholder matches; a running or completed namesake does not
refuse the pin or shadow a later placeholder. An unnamed `x=~HHMM` member
always records a fresh unnamed row, even when a planned placeholder exists.

**Why.** The placement suffix says when, not what. Bryan's 2026-12-01 report
said a clock pin could "create a new pomodoro instead of using the existing
one (and the task links it contains)."

Rejected alternative: always creating a fresh row for a named clock pin drops
the planned lineup and leaves a stale placeholder behind.

**Cost.** Target selection uses the staged day contents for each stack member.
Bob must keep clock placement and placeholder selection aligned as earlier
members change the ledger, and stale or occupied clock pins still refuse.

**Reopens when.** The named-token placeholder selection changes, or the
counted-links rule changes.

Evidence: `plan:202612/clock_pin_reuses_named_placeholder.md` and the
`fix(capture): reuse named clock-pin placeholders` landing commit.

[[decisions:gap-fill-tokens-pin-the-clock]]
