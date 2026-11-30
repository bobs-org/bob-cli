---
keyword: Hidden Walk Marks Refresh On Show
summary: Hidden-panel walk attention refresh is lazy — vault events while hidden only mark the marks dirty; the next show refreshes.
metadata:
  status: accepted
  decided: 2026-11-30
---

*Accepted · project*

**Applies to.** Bob Mac Capture's idle agenda and `WalkAttentionStore`; the
`WalkAttentionRefreshPolicy` hidden-debounce constant (retained for compatibility);
[[decisions:idle-capture-mirrors-walk-attention]] claim 4.

**Claim.** Hidden-panel walk refresh is lazy:

1. A relevant filtered vault event while the panel is hidden only marks the walk
   marks dirty. It spawns no background whole-vault `bob walks` scan.
2. The next panel show refreshes when the marks are dirty, missing, or at least
   60 seconds old, and otherwise paints the cached marks.
3. Hiding the panel drops any pending visible trailing scan instead of
   re-arming it on a hidden delay; the dirty flag survives until the next show.
4. Visible trailing debounce (2 s), the show/missing/60-second rule, and the
   immediate launch, submit, wake, unlock, day or clock change, and Recheck Bob
   triggers are unchanged.

**Why.** The walks scan is whole-vault, and the 8 GB MacBook target of epic
`bob-cli-s9` pays page-ins for background work Bryan never sees. A hidden scan
finishes into a panel nobody is looking at; the very next show would revalidate
anyway. Marking dirty while hidden keeps the facts Bob owns (no Swift-side
recomputation, still through the thin-client `bob walks` lane) while removing
one background whole-vault scan per hidden vault burst. Rejected alternatives:

- **Keep the 10-second hidden debounce.** That is the status quo ante from
  [[decisions:idle-capture-mirrors-walk-attention]] claim 4: every hidden vault
  burst still pays a whole-vault scan whose result is unseen until show.
- **Stop observing vault events while hidden.** Dropping the dirty mark would
  paint stale marks on show until the 60-second age bound fires, instead of
  refreshing at once.
- **Refresh hidden scans on a longer delay.** Any non-zero hidden delay still
  spends the scan while hidden; the show-time check already bounds staleness.

**Cost.** Marks shown after a hidden burst are at most one show-refresh behind
instead of at most one hidden-debounce behind; the first paint after show waits
for the scan when the cache is dirty.

Evidence: epic `bob-cli-s9` phase `mac-walks` (bead `bob-cli-s9.17`);
approved plan `plan:202611/bob_obsidian_mac_latency.md` with reviewer decision
`walk_marks_lazy = yes`; bob-mac-capture `WalkAttentionStore.vaultDidChange`
lazy guard plus `panelVisibilityDidChange` hide-cancels, and
`docs/reference/mac-capture/idle-agenda.md` walk-attention refresh paragraph.

**Reopens when.** The `bob walks` cost stops mattering on the smallest Mac
target, the idle agenda gains a hidden consumer of walk marks, or a measured
show-latency regression outweighs the saved background scans.

Partly supersedes [[decisions:idle-capture-mirrors-walk-attention]]: it retires
the 10-second hidden-debounce half of claim 4; the independent refresh lane,
the date guard, the visible 2-second debounce, the show/missing/60-second rule,
and the immediate triggers there remain in force.
