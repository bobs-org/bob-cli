---
keyword: The PENDING Badge Says WIP
summary: >-
  The PENDING lane's badge in daily `bob-plan` blocks and on `dash.md` is labelled WIP; the
  lane, its walk group, its `PENDING Tasks` section, and every machine name stay PENDING.
aliases:
  - WIP badge
  - pending badge
metadata:
  status: accepted
  decided: 2026-12-26
---

**Applies to.** The bob-ledger-tools lane badges in daily `bob-plan` blocks and on
`dash.md`, and the text of a `bob-plan` block that names a badge: tooltips, accessible
labels, and cap warnings.

**Claim.**

1. **Only the badge is renamed.** It reads `WIP n/cap`. The lane is still PENDING in
   `bob plan`, the `]s` walk, notices, the Task Card chip, config keys, and JSON.
2. **The link keeps its target.** The badge opens `dash#PENDING Tasks`, a heading in
   Bryan's vault, so a badge's label never builds its link.

**Why.** Bryan asked for the shorter name so that the row of daily badges is less likely
to wrap. WIP was already the walker footer's label for this lane.

**Cost.** One lane has two names on screen, and `bob plan` words its cap warning
differently from the block.

Evidence: bead `bob-cli-17s`; "Work badge colors" in `docs/dashboard.md`;
`DASHBOARD_LANES` in bob-ledger-tools.

**Reopens when.** The two names confuse Bryan, or he wants the whole lane called WIP.

Partly supersedes [[decisions:task-lanes-are-sticky]]: claim 8's "only dash and chip labels
say PENDING" no longer covers the badges.
