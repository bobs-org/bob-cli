---
keyword: Agent Tasks Land In Today
aliases:
  - today links for agent tasks
  - automatic agent link
  - agent task home rule
summary: >-
  Bob links an agent's task into today when `#agent` is added and again at pickup, at most
  once a day; Capture adds `#agent` only to a task with a block ID outside the inboxes.
metadata:
  status: accepted
  decided: 2026-12-26
---

**Applies to.** `bob capture`, `bob agents today`, and the `agents` step of `bob tick` in
bob-cli; the Task Card's Agent and Tags stages in bob-plugins; the home and name card in
Bob Mac Capture.

**Claim.** A task that an agent works on today is linked in today's note without a second
gesture, whichever surface launched the agent.

1. **Two moments.** Adding `#agent` in Capture or on the Task Card links the task in the
   same action. When an agent picks a task up, `bob tick` checks again and adds the link if
   today has none. The second moment covers Keep notes, `#bob(...)` prompts, mobile, and
   tasks that were Blocked when tagged.
2. **One planner in bob-cli gives the outcome and the words.** An open task is `linked`. One
   that today has, in any Pomodoro or snoozed for later today, is `present`. A Blocked or
   future-dated task is `blocked`: it keeps its date and prerequisites, and its link waits
   for the pickup. Without a ready daily note it is `deferred`. The plugins mirror the
   planner against the shared vectors.
3. **At most once a day.** A receipt records every task that today has had, so a link Bryan
   removes stays removed (`settled`).
4. **Never into a running session.** An automatic link goes under the first open untimed
   Pomodoro of the task's type, or a new one. A destination typed in the draft wins.
5. **No `#agent` from Capture without a home and a block ID.** A dry run says what is
   missing. A real run writes nothing and refuses with `agent_home_required`. An inbox task
   moves, is tagged, and is linked in one write. The Task Card makes the block ID itself and
   dims `#agent` in an inbox.
6. **A linking problem never stops the tag.** The pickup check repairs it.

Tagging by hand in Capture or on the Task Card confirms the task and raises Ready to Next,
like any pull into today. A pickup link changes only the daily note. Taking a request back
keeps the link.

**Why.** Handing a task to an agent is work on that task today, so the day should show it.
Bryan already linked 112 of 124 agent tasks by hand, so the rule only has to catch what
slips through. Tagging alone would have caught 3 of the 12 misses; the rest came from the
phone or were Blocked. 126 of his 127 first links went under an untimed Pomodoro, and an
automatic link in a running session would take minutes from it. Today can name a task only
by its block ID, and an inbox task has no type to pick a Pomodoro by.

**Rejected alternatives.**

- **Link inside the agent's claim.** Servers make the claims, and they must not write the
  daily note ([[decisions:servers-queue-note-writes]]). A queued claim would also wait
  whenever today's note has uncommitted changes.
- **Ask at pickup.** That is the second gesture this removes, and the rule never has two
  places to choose from.
- **Link a Blocked task when it is tagged.** Capture's link gesture removes the date or
  prerequisites that hold it, so the agent could start early.
- **Refuse to tag a Blocked task.** Bryan did it 6 times in 12 days, and 4 of those launched
  later.

**Cost.** Some drafts that worked now refuse (grammar 64). A draft that newly tags `#agent`
previews slower, by up to about 45 ms in all, inside its budget. The pickup link needs a
running `bob tick` on its writer host and arrives up to about five minutes after the pickup
syncs. The Task Card carries a copy of the rule. A link is not a time record: about a
quarter of pickups still end the day with no time logged.

**Reopens when.** Bryan wants agent tasks in his running session, wants a removed request to
take its link along, often launches from an inbox on the Task Card, or a link should also
record time.

**Evidence.** `plan:202612/agent_task_today_links_1.md` with its reviewer answers
`running_session = no`, `inbox_on_card = dim`, `take_back_unlinks = no` and
`record_today_link_rule = yes`;
`research:202612/agent_task_today_links/agent_task_today_links__final.md`
(`file:explicit:6843e49d8a5e060fedf5a1c2`); epic `bob-cli-183.1`; `docs/agents.md` § Today
links; `tests/fixtures/agent_today/vectors.json`; bob-cli `72f6cad1f`, `2e8afc695`,
`d536b97c1` and `ecb4316d5`; bob-plugins `327dfce3`; bob-mac-capture `8ca55d24`.

Supersedes in part, for a newly added `#agent` only,
[[decisions:capture-tags-existing-tasks]], [[decisions:capture-edits-sase-blocks]] and
[[decisions:capture-notes-carry-task-edits]]. It stays inside
[[decisions:unblocked-tasks-are-offered]], which rejects guessing the next task: here Bryan
has already acted on this one. It builds on [[decisions:task-lanes-are-sticky]],
[[decisions:today-is-read-from-the-ledger]] and
[[decisions:capture-keystrokes-have-latency-budgets]].
