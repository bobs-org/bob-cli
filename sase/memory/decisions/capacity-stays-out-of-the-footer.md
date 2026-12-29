---
keyword: Capacity Stays Out Of The Obsidian Footer
summary: >-
  Obsidian's status bar shows no machine capacity; Bob Mac Capture's menu bar item is the
  one that is always visible, and Obsidian shows room only where a machine is chosen.
aliases:
  - capacity footer
  - footer capacity item
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** The Obsidian status bar, Bob Ledger Tools' `api.machineCapacity`, and the
Task Card's Agent stage.

**Claim.** Obsidian's status bar shows no machine capacity. Bob Mac Capture's menu bar
item is the one that is always visible. Obsidian shows room only where a machine is
chosen, on the Task Card's Agent stage, and asks bob only while that is open.

**Why.** Bryan asked for the footer item to go a day after it landed: the Mac menu bar
shows the same thing whatever window is open, so the footer copy wasted space. Rejected
alternatives:

- **A setting to hide it.** That keeps a second copy to maintain that nobody wants on.
- **A narrower item with dots only.** It is still a copy.

**Cost.** On a computer without Bob Mac Capture, no count is always on screen. There, run
`bob agents capacity`. The Task Card's count comes a moment after the stage opens, because
nothing has asked bob before.

**Reopens when.** Bryan works in Obsidian on a computer without the Mac app, or turns the
menu bar digits off.

**Evidence.** Task bead `bob-cli-1a5`; `plan:202612/remove_capacity_footer.md` with its
reviewer answers `drop_panel = yes` and `record_decision = yes`; Bob Ledger Tools 1.235.0.

Retires only the footer item of [[decisions:capacity-glance-shows-room]]. Asking bob only
while the stage is open follows [[decisions:hidden-walk-marks-refresh-on-show]].
