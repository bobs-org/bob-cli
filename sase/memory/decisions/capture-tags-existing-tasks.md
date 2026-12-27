---
keyword: Capture Tags Existing Tasks
aliases:
  - existing-task tags
  - tag existing task capture
  - plus-target tag edit
summary: >-
  `%o:<tag>` may add tags to one open task through an explicit marker-only
  `@route+id` target; group conflicts refuse instead of replacing stored tags.
metadata:
  status: superseded-in-part
  decided: 2026-12-17
  superseded_by:
    - decisions:capture-edits-sase-blocks
    - decisions:capture-notes-carry-task-edits
    - decisions:agent-tasks-land-in-today
---

**Applies to.** bob-cli Capture parsing, completion, preview, and commit; Bob Mac Capture remains a thin client.

**Claim.** `%o:<tag>` may edit an existing task only on an explicit, resolved, marker-only `@route+id` item. It adds tags to one open task and preserves its status, dates, prerequisites, children, unrelated line content, and daily ledger. Missing, duplicate, ambiguous, non-task, and closed targets refuse. Task text, children, drawers, toggles, retypes, relationships, and other operations cannot share the item. A tag already present is an idempotent success. Repeated directives and two requested tags from one group still refuse within a draft. New tags use the ordered catalog and canonical spelling. A different stored member of the same agent or clock group refuses with `tag_conflict`; it does not replace that member. Task Card Tags remains the explicit group-swap gesture. Capture uses the shared task-line tag editor, preserves protected ranges, honors project ownership of `#hide`, warns when `#hide` skips Next or In Progress lane review, and retains the final signed-agent guard.

**Why.** The explicit plus marker distinguishes a tag-only edit from the existing Ensure Next meaning of bare `@route+id`. Reusing the task-line editor keeps tag placement and protected-markup behavior consistent. Refusing a different group member avoids silently changing agent intent or clock behavior during a quick capture. Completion stays catalog- and draft-shape-only, so menu keystrokes do not read stored tasks; stored-line checks happen during preview and commit against the staged snapshot.

Rejected alternatives:

- **Treat bare `@route+id` as a tag edit.** It already means Ensure Next and moves the task link; the new action must not change status or the ledger.
- **Replace an existing group member.** A capture draft should not silently swap agent requests or clock semantics; use Task Card Tags for that explicit choice.
- **Read target tasks while completing each menu keystroke.** It adds disk work to the latency-sensitive editor path; preview and commit provide authoritative target validation.
- **Extend tagging to colon links, closed tasks, or items with prose and modifiers.** Those forms already have distinct link, toggle, note, and task-creation meanings; keeping the exception narrow protects them.

**Cost.** Grammar 51 (`feat(capture)!`) adds the `task_tag` parse mode and a guarded existing-note scan at preview/commit. The batch planner must preserve stale-file checks and roll back all writes when any target or later item refuses. Completion remains a bounded catalog and draft parse. Agent signing still refuses any added agent request.

**Reopens when.** A future explicit action authorizes replacing an existing group member, a separately designed syntax authorizes tagging colon-linked or closed tasks, or measured preview latency exceeds the capture budget.

**Evidence.** `plan:202612/tag_existing_capture_tasks.md`; bob-cli `tests/cli/capture/task_tags.rs` and `tests/cli/capture/complete_directives.rs` cover the guarded edit, refusals, completion, and selected group policy.

Supersedes in part [[decisions:capture-percent-o-tags-tasks]] and [[decisions:capture-percent-o-writes-off]] for the former new-task-only restriction. The accepted catalog, spelling, ordering, and existing-clock-conflict rules continue to apply.

Superseded in part by [[decisions:capture-edits-sase-blocks]]: a marker-only @route+id item may also set, replace, or clear the task's SASE block, optionally arming #agent with %o:agent; every other operation still cannot share the item.

Superseded in part by [[decisions:capture-notes-carry-task-edits]]: notes for the same task may share the item with a tag.

Superseded in part by [[decisions:agent-tasks-land-in-today]], for a newly added `#agent` only: an item that newly adds `#agent` also links the task into today's note and raises Ready to Next, and it refuses while the task sits in an inbox. Every other tag still leaves the status and the daily ledger alone.
