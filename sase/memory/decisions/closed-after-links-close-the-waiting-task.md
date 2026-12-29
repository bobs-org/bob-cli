---
keyword: Closed-After Links Close the Waiting Task
aliases:
  - close-after labels
  - closed after
summary: >-
  Finishing a task in Bob also finishes every open task whose `closed after`
  links are now all met, unless closing it needs Bryan; agent reports for
  non-question tasks get that label by default.
metadata:
  status: superseded-in-part
  superseded_by: decisions:question-reports-close-with-their-question
---

**Applies to.** `bob-cli` (`bob capture`, `bob task relate`, `bob task close-after`,
`bob agents accept`, `bob ref create -R`, `bob relations`), `bob-plugins` (Bob Ledger
Tools, Task Status Cycler, Bob Navigation Hotkeys), Bob Mac Capture, and the Bob vault.

**Claim.** A label listed in `relations.close_after_labels` (configured as
`closed after`, inverse `closes`) closes the waiting task only when the task it points
to is finished through Bob, never when the link is added.

1. **When a link is met.** A `closed after` link is met when its target is Done. If the
   target was replaced (`dependents: move` or a merge), Bob follows the replacement
   chain even through a Done task, sharing the traversal used by
   [[decisions:agents-wait-on-their-tag]]. Every `closed after` link on the waiting
   task must be met, and at least one must be settled in the current step. Adding or
   renaming the link closes nothing, even when the target is already Done.
2. **Normal finish and chains.** A closing waiting task gets `[x]`, `[completion::]`,
   and the other task's `closed_at` minute
   ([[decisions:task-lines-carry-birth-and-close-minutes]]), frees its dependents, and
   counts as finished for downstream waiting tasks in the same step (visiting each task
   at most once so cycles terminate). Waiting tasks closed this way are never offered as
   next tasks in the same step ([[decisions:unblocked-tasks-are-offered]]). An unnamed
   waiting task is edited by line without minting a block ID.
3. **Held tasks and cancels.** If closing a waiting task would need Bryan, Bob leaves it
   byte-for-byte unchanged and reports the reason: `blocked`, `open_requirement`
   ([[decisions:task-reqs-are-met-with-their-task]]), `open_subtask`, `planned_today`
   (judged on the post-step day note;
   [[decisions:closing-a-planned-task-asks-how-long-it-took]]), `repeats`
   ([[decisions:bob-owns-recurring-occurrence-spawn]]), `question`
   ([[decisions:questions-file-before-done]]), `email`, `event`, `project`, or `agent`.
   When the other task is cancelled without a replacement, waiting tasks stay open as
   `canceled` and the notice names them.
4. **Fire once, one authority.** A reopened waiting task stays open; `bob task reconcile`
   and scheduled jobs never close tasks for this label. Following
   [[decisions:project-cancel-takes-its-work]], one Rust planner in `bob-cli` owns the
   rule and every user-facing sentence ([[decisions:relation-labels-carry-descriptions]]).
   Obsidian calls `bob task close-after` through Bob Ledger Tools `api.closeAfter` after
   Took settling and walk landing only when its in-memory relation index sees a
   candidate (so ordinary closes spawn no process), with session undo. Bob Mac Capture
   renders Bob's flag and sentences verbatim.
5. **Default label on agent reports.** `highlights.report_task_relation` (`closed after`)
   labels the reading task created by `bob ref create -R` for the asking task. Reports
   that answer a [[glossary:question-task]] keep a plain link. Invalid or
   immediate-close settings fall back to a plain link with one warning so report intake
   never stalls. Queued reports carry the authored LINKS text unchanged
   ([[decisions:servers-queue-note-writes]]).

Contract details live in `docs/task-relations.md` §25, `docs/highlights-create.md`, and
`docs/agents.md`.

**Why.** In the vault audit, 38 of 39 work reports were closed before the work they were
for (median ~23 hours earlier) because every existing closing label acts when added,
whereas 6 of 11 question reports outlived their question and only 4 of 132 completed
agent tasks were closed through Accept. Waiting on the actual managed finish lets
reports close with their work without marking unread question reports done or abandoning
useful reports when work is cancelled.

**Rejected alternatives.**

- **Cancel waiting tasks when the target is cancelled.** Cancelling a reading task marks
  its reference `abandoned`, which can discard a report worth keeping or already read.
- **Label question reports by default.** Over half of question reports were still read
  after the question closed.
- **Put the label in `complete_labels` or close on add when already Done.** That turns
  it into a second `implemented by` and would close late-arriving reports unread.
- **Enforce continuously in `bob task reconcile` or cron.** Reopened waiting tasks would
  be closed again against Bryan's edit.
- **Offer or ask at close time, like `starts after`.** Bryan already stated the intent
  when choosing the label.
- **A JavaScript twin planner in Obsidian.** Two planners would drift and
  `bob-navigation-hotkeys` lacks bundle room.

**Cost and limits.** Waiting reports remain open until their work finishes (about 9 at
once in recent history). Raw checkbox clicks, phone ticks, and calendar settling do not
run the rule; `bob task close-after` repairs missed finishes by hand. A report still in
the write queue when its target closes arrives open and stays open. A task pair carries
one [[glossary:task-relation]] label, so relabeling `closed after` to `implemented by`
closes immediately. Finishing a [[glossary:reference-task]] this way marks its reference
read just as a manual finish does.

**Reopens when.** Bryan wants target cancellation to cancel waiting tasks, wants
question reports to close with their question, wants background enforcement for phone or
raw-checkbox closes, or wants a per-report label flag on `bob ref create`.

**Evidence.** Approved plan `plan:202612/closed_after_links.md` (epic `bob-cli-195.1`,
reviewer decisions `canceled_target = open`, `question_reports = plain`,
`closed_after_record = yes`);
`research:202612/closed_after_links/closed_after_links__final.md`; bob-cli `d149711e7`,
`110867466`, `7b361508f`, `dfed65d12`, `d0d1c4a47`; bob-plugins `c03be146`, `1054c0df`;
bob-mac-capture `16060aa9`; `docs/task-relations.md` §25, `docs/highlights-create.md`,
`docs/agents.md`, and `tests/fixtures/close_after/vectors.json`.

Only the plain-link exception for question reports in clause 5 and its rejected
alternative is retired; see
[[decisions:question-reports-close-with-their-question]].
