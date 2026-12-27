---
aliases:
  - relation
  - LINKS line
  - LINKED FROM line
---
# Task Relation

*Requested · project*

A directed, optionally labelled link from one task to another, inert unless its label
carries an effect. It is authored on
the source task's 🪢 **LINKS:** line and mirrored on the target task's generated 🪢
**LINKED FROM:** line. The generated LINKED FROM line also lists enabled-by-default [[task-mention]]s
(`(💬 mentions)` entries), which are not relations. Add one with Capture `~` / `~~` or the Task Card `l` / `⇧L`
gestures. A relation is distinct from a Pomodoro [[task-link]]: it never blocks a task,
counts as a Pomodoro Task Link, or changes its schedule, priority, or freshness.
A reusable label carries a one-sentence description, required before its first use, while
a one-off label carries none.
An unlabelled relation is a plain link, and a plain link and a [[task-dependency-link]]
never join the same task pair in either direction: adding a dependency absorbs the plain
link, and only an explicit Task Card stage gesture releases a dependency into a plain link.
Committing a configured cancel, complete, or merge label through capture or the Links
stage cancels the source, completes it, or merges it into the target by copying its notes
and cancelling it, respectively, at commit time; see [[task-merge]].
For a cancel or complete label configured with `dependents: move`, committing it
re-points the source's open [[task-dependency-link]] dependents to the target before
the source closes, and records each move on the closed source as a frozen 🧱 **MOVED:**
line; moved dependents are never offered and never transiently unblocked, while a
dependent that cannot wait on the target stays and is freed by the close as today. A
MOVED line is history only: it is neither a Task Relation nor a Task Link, and nothing
ever reads it as input.

A relation whose label is a configured successor label (such as `starts after`) also
offers its source as a [[successor-offer]] when its target is parked (left Pending with
no live Task Link today) or done. The relation never blocks the task, but a label in
`relations.agent_wait_labels` holds the source's `#agent` launch until the target lands.
Its mirror reads `starts before`.
