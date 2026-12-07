---
keyword: Empty Gap Bullets Track Unnoted Gaps
summary: Bob stores childless pin-only bullets for settled noteworthy gaps without changing ledger-derived measures.
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and the Bob vault.

**Claim.** A childless `- **HHMM**` row in `## Gaps` is a Bob-owned, pin-only
projection for a settled, unnoted gap at least `gaps.note_prompt` minutes long.
It stores no range or duration; its geometry is read from the ledger. Empty
bullets never count as noted, change span, tracked time, Gap Time, coverage, or
Worked, suppress an offer, or enter Log Recall. Bob inserts, prunes, and
re-pins childless bullets through the `bob capture`, `bob task reconcile`, and
`bob gcal sync` daily-note writes; `bob gaps sync` is the explicit history
writer. `gaps.track_empty: false` disables insertion. A bullet with text or
children is human-authored prose and Bob does not delete or move it. Typing or
using a note action transforms an empty bullet into a Gap Note in place. There
is no automatic history backfill.

**Why.** Since Gap Notes launched on 2026-12-03, Bryan noted 27 of 31 settled
noteworthy gaps; the four misses were the largest (5h 10m total) and arose
where the offer engine does not run or a client lost the prompt. A stored pin
survives client failures and gives the user a cursor-addressable inventory,
while all time measures remain derived from the ledger.

**Rejected.** Painted-only ghosts, which disappear outside supported views;
stored ranges or durations, which duplicate ledger geometry; storing the live
tail; and automatic history backfill.

**Cost.** Scaffolding rows share a prose section with authored notes. Raw edits
can leave a short drift window until the next reconcile, and vault sync gains
some row churn.

**Reopens when.** Vault-sync conflicts appear in the first weeks, the bullets
feel like homework, or Bryan wants `## Gaps` to be authored-only again.

Evidence: `research:202612/unnoted_gap_inventory/unnoted_gap_inventory__final.md`;
epic `bob-cli-v3`; implementation commits `ca29d5f0` and `93fc009e`.
