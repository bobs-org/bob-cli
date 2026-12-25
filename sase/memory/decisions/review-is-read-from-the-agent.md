---
keyword: Review Is Read From The Agent
summary: >-
  REVIEW is the `[/]` tasks whose linked agent waits on Bryan, computed when Bob reads the
  agent note; it is never a stored checkbox, tag, or field, and PENDING is the rest.
aliases:
  - review lane
  - read-time review
  - needs review status
metadata:
  status: superseded-in-part
  decided: 2026-12-24
  superseded_by: decisions:lane-sections-follow-the-lanes
---

**Applies to.** bob-cli `bob plan`, `bob walks` (`w`), and `bob task reconcile`; the
bob-ledger-tools REVIEW badge, rows, and `api.isInReview`; the bob-navigation-hotkeys lane
notices and Task Card; the REVIEW section of `dash.md`.

**Claim.**

1. **REVIEW is a lane Bob reads.** A task is in REVIEW when it is `[/]`, visible in its
   lane, and its own line links an agent that waits on Bryan by the one rule in
   [[decisions:agent-walk-counts-waiting-tasks]]. Failed and asking runs count too.
2. **Nothing is stored.** No checkbox symbol, tag, or field marks REVIEW, and an agent's
   return never writes the task line. The task leaves REVIEW when the run is answered or
   the task is closed.
3. **PENDING is the rest.** REVIEW + PENDING always equals the visible `[/]` tasks. If Bob
   cannot tell, the task stays in PENDING. An invalid `agents:` config makes REVIEW
   unavailable, never 0.
4. **The limit only warns.** `plan.max_review` (default 8) colors the badge and adds a
   warning. It never blocks a launch.

**Why.** Bryan asked for a "needs review" task status that is set when an agent returns.
PENDING mixed moving work with work stuck on him: 41 of the 54 `[/]` tasks on 2026-12-24
had an agent waiting. He approved a lane instead of a status. Rejected alternatives:

- **A stored `[R]` checkbox.** Each return, about 30 a day, would write a task line that he
  also edits in his morning review. Many places list the open checkboxes by hand, and one
  that missed the new symbol would drop the task without an error. It is also a second copy
  of a fact the agent note holds, as in [[decisions:today-is-read-from-the-ledger]].
- **Returned runs only.** Failed runs also wait on Bryan, and `]a` already visits them.
- **Declined and unknown runs too.** `]a` skips them, so the badge would promise stops the
  walk does not make.

**Cost.** Raw Markdown still says `[/]`, and Bryan cannot mark a task as needing review by
hand. Two engines must stay equal; vectors L1-L12 pin both. A headless `bob query` cannot
list the lane.

Evidence: `research:202612/needs_review_lane/needs_review_lane__final.md`; approved plan
`plan:202612/needs_review_lane_1.md` (epic `bob-cli-15t.1`, `memory_review_record = yes`);
bob-cli `0a33d1212`; bob-plugins `858d5ba2`, `b5b60dc4`, and `b16f41f8`; `docs/plan.md`
"The REVIEW lane"; `tests/fixtures/walks/review-lane.json`.

**Reopens when.** The raw `[/]` misleads Bryan where the plugins do not run. The badge,
limit, and section would stay, and only the membership test would change.

Partly supersedes [[decisions:task-lanes-are-sticky]]: it retires only the label rule in
claim 8, that dash and chip labels call every `[/]` task PENDING.

Superseded in part by [[decisions:lane-sections-follow-the-lanes]]: "nothing is stored" no
longer covers a task's section in its note. Still no checkbox, tag, or field marks REVIEW.
