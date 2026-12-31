---
keyword: Question Task
aliases:
  - question
  - answer bullet
---

A `#task` whose effective [[task-type]] is `QUESTION`, the type that `questions.type`
names in Bob's config. Its **answer bullet** is the one managed `🅰️ **ANSWER:**` row
beneath it: a one-line answer with who wrote it and when, and optional details. No agent
name in the lead means Bryan wrote it.

Agents or Bryan may answer while the task is open; an agent on a question's bead uses
`sase bob answer`. The task becomes Done only once it is settled — its answer is filed as
a [[record-note]] in the question album with links both ways, or Bryan declines a record
(marking the answer bullet `· ❓ no record`, with or without answer text) — and only
Bryan files, declines, or closes. A declined question can still be filed later.
Cancelling files nothing. Naming a [[pomodoro]] never changes a question's type.

It is not a SASE question (`/sase_questions`), not a Blocked `[?]` task, and never
inferred from a `?` in the title. Recurring tasks, [[event-task]]s, reading tasks, `^prj`
lines and `#gtd` checklist rows never count. See `docs/questions.md` and
[[decisions:questions-file-before-done]].
