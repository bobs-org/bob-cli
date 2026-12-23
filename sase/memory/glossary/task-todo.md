---
keyword: Task TODO
aliases:
  - TODO marker
  - TODO pill
  - unfinished TODO
---

A point in an open `#task` that still needs an answer, written in the task's own text. A
marker is uppercase `TODO`, an optional `(owner)`, then `:`, as in `TODO(bryan): pick a
host`. A requirement, note or checklist row that says only `TODO` or `TODO(owner)` counts
too. `TODO pick a host`, `TODOs`, `todo:`, `#TODO:` and `` `TODO: x` `` in backticks do not.

Bob counts markers in the task's title, its notes, its open [[task-requirement]]s,
unchecked checklist rows, [[task-drawer]] entries, and its one valid [[sase-block]]. A
nested `#task` keeps its own count. Dropped, carried or checked rows, logs, managed link
lines, other code fences, quotes and comments never count, and a closed task counts 0. The
count is derived from the text each time and never stored.

Obsidian paints the marker navy on gold and ends the task line with a pill such as
`TODO 2`. The same pill follows a [[task-link]] and shows on Tasks query rows. On an open
task tagged `#agent` the task line reads `⚠ TODO 2`. Bob asks before a write newly arms such
a task, but a TODO never changes a lane, status, freshness or walk, and never blocks a close
or a dispatch ([[decisions:task-todos-ask-but-never-block]]).

Three older uses of the word are unrelated: `TODO` as the Tasks plugin's status type for a
Ready task; the "visible TODO pool", the freshness-gated Ready backlog; and the `TODO` or
`TBD` that `bob prose` reads as an empty section. See `docs/task-todos.md`.
