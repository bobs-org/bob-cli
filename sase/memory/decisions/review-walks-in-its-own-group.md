---
keyword: Review Walks In Its Own Group
summary: >-
  Due `[/]` tasks whose agent waits on Bryan walk in REVIEW, after PROJECTS and before
  PENDING; the group only regroups PENDING rows, and answers follow the row's base group.
aliases:
  - REVIEW group
  - in_review tier
  - eleven-group walk
metadata:
  status: superseded-in-part
  decided: 2026-12-25
  superseded_by:
    - decisions:ref-tasks-walk-after-review
    - decisions:review-tasks-do-not-decay
---

**Applies to.** bob-cli `bob freshness` (schema 18 and later) and `bob walks`; the
bob-ledger-tools review queue and footer (freshness namespace v16 and later); the
bob-navigation-hotkeys review keys; Bob Mac Capture's idle-agenda `s` mark.

**Claim.**

1. **The walk has eleven groups:** PRE → GMAIL → NEW → PROJECTS → REVIEW → PENDING → NEXT
   → RECURRING → TICKLER → ROTTEN → POST. REVIEW is a commitment group.
2. **REVIEW regroups; it never adds.** Groups are worked out by the older rules first,
   GMAIL included. A row still in PENDING moves when its agent waits by the one rule in
   [[decisions:agent-walk-counts-waiting-tasks]]. No other group gives up a row. What is
   due, and the total, do not change.
3. **Answers follow the base group.** `base_tier` stays `pending`, so keep counting,
   decay, and Alt+F, Alt+N, and Alt+P act as they do on a PENDING row.
4. **If Bob cannot tell, the row stays in PENDING.** An agent that returns after the task
   was confirmed that day does not bring it back; `]a` covers it.
5. **The machine name is `in_review`; the label is REVIEW.** It shares TICKLER's blue, and
   an eye tells them apart.

**Why.** Bryan asked for tasks that need review to walk in their own group. In the plan's
example, 41 of the 49 PENDING stops waited on him and 8 were still moving. The place,
approved in the plan review, is the order the badges and dashboard use, and finished work
gets an answer before work that is still moving. Rejected alternatives:

- **Right after PENDING,** as `bob-cli-16d` first proposed. The walk would then disagree
  with the badges and the dashboard.
- **The machine name `review`.** The agent walk already uses it for its own group, which
  is painted green, so REVIEW would have looked like NEXT.

**Cost.** Two engines must agree on agent facts as well as task lines. REVIEW answers fall
outside the PENDING keep rate. The REVIEW badge counts every waiting task, due or not, so
it can be larger than the group.

Evidence: approved plan `plan:202612/better_review_lane.md` (epic `bob-cli-16k.1`,
`walk_place = before_pending`); bob-cli `080a0cad1`; bob-plugins `84fcf1c7` and
`f46b0923`; bob-mac-capture `a9de7354`; vectors IR1–IR16 in `docs/freshness.md`.

**Reopens when.** REVIEW rows need answers of their own, or Bryan wants a task he already
confirmed today to walk again when its agent returns.

Partly supersedes [[decisions:gmail-tasks-walk-in-their-own-group]]: it retires only the
list of ten groups.

Superseded in part by [[decisions:ref-tasks-walk-after-review]]: only the list of eleven
groups and the PENDING fallback for reading tasks with unreadable agents are retired. The
walk now has twelve groups, with REF between REVIEW and PENDING, and a due reading task
with an unreadable agent walks in REF (unless a newer reply puts it in GMAIL).

Superseded in part by [[decisions:review-tasks-do-not-decay]]: only claim 3's keep
counting and decay are retired. A REVIEW row's keep stamps without counting and never
opens the decay card; its other answers still follow the base group.
