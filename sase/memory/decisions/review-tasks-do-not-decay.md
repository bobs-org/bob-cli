---
keyword: Review Tasks Do Not Decay
summary: >-
  A `[/]` task in REVIEW never decides: its due keep only stamps, holds the streak, asks
  and logs nothing, and never opens the decay card; Next and Ready still decay.
aliases:
  - review decay hold
  - in review not counted
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** bob-cli `bob freshness`; the bob-ledger-tools review queue and freshness
marks; the bob-navigation-hotkeys keeps and decay card.

**Claim.**

1. **A WIP task whose agent waits on Bryan never decides.** Waiting is the one rule in
   [[decisions:agent-walk-counts-waiting-tasks]]. A due keep stamps `[fresh::]`, leaves
   `[keeps::]` as it is, asks and logs nothing, and says `in review · not counted`, even
   at the limit.
2. **The lane decides, not the walk group.** An email task in WIP whose agent waits is in
   REVIEW while it walks in GMAIL, so it does not decide there either.
3. **The streak holds.** Once the agent stops waiting, the old count applies, and the next
   due keep can open the card. A card already open when the agent returns writes nothing.
4. **Next and Ready tasks still decay,** whatever their agent does: they are not in the
   REVIEW lane.
5. **If Bob cannot tell, the task decays as before.** A missing or unreadable agent note
   never pauses decay.

**Why.** A keep counts as evidence that a task is stalled. A returned task is not stalled:
its work is done and waits on Bryan, so stepping it down to Next would hide finished work.
Rejected alternatives:

- **Restart the streak.** An agent's return would then wipe out real evidence from before
  it, and a task could avoid the card by returning now and then.
- **Count, but never ask.** The count would grow while the task waits, so the card would
  open on the first keep after Bryan answers.
- **Test the walk group.** It misses email tasks, which walk in GMAIL.

**Cost.** A returned task can stay in REVIEW with no question; the REVIEW badge and `]a`
are what surface it. Two engines must agree on one more rule.

Evidence: approved plan `plan:202612/review_tasks_do_not_decay.md` (`streak = hold`);
beads `bob-cli-16e` and `bob-cli-1al`; vectors IR9 and IR17 in `docs/freshness.md`.

**Reopens when.** Returned tasks pile up in REVIEW unanswered for weeks.

Partly supersedes [[decisions:task-decay-is-one-ladder]] (that every due WIP keep counts)
and [[decisions:review-walks-in-its-own-group]] (that keep counting and decay act as they
do on a PENDING row).
