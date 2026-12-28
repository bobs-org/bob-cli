---
keyword: Task Requirement
aliases:
  - req
  - task req
---

A Markdown checkbox child of a `#task` line or of another requirement that does not
itself carry `#task`. Following structural parents reaches exactly one owner task.
Depth is 1 under the owner and grows with each req ancestor; it is computed, never
stored. A nested `#task` child is a subtask, not a requirement: it starts its own
ownership boundary.

A req is **met** or **moot** with its owner and never written as completed. Pending
`[ ]` bytes stay `[ ]` under a done or cancelled owner. The only Bob writes are drop
(`[ ]` → `[-]` plus an optional Cancel Log), restore (`[-]` → `[ ]`, keeping the
log), carry (the line becomes a `[>]` stub via [[task-split]]), and demote
(bringing the task back turns its `[>]` stub into `[ ]` again). A descendant
under a dropped or carried ancestor is Excluded, never called met. A req never has
`#task`, `[created::]`, a lane, freshness, priority, a schedule, dependencies,
[[task-link]]s, walk rows, Ready-cap or Today membership, or stats. It may have
child notes, child reqs, a trailing `^anchor`, a Cancel Log when dropped, and one
trailing `[created_at::]` birth minute (before any `^anchor`) when Bob witnessed it
being added after its task's creation session; reqs born with their task stay plain
([[decisions:requirements-carry-their-birth-minute]]). Depth above 16 is refused.

Obsidian and Bob Mac Capture draw one constant requirement mark in the owner's ink
(teal on the Mac). It is a hollow `◇` while pending, a filled `◆` when met, faded when
moot or excluded, slashed when dropped, and `→` when carried. Indentation alone shows
depth. The Mac draft keeps the real `[ ]` bytes as a teal chip. Plain text surfaces
print `◇`. The mark never ticks. Teaching copy: *Met when this task closes. Drop it or
make it a task if the scope changes.*

A task that owns any req keeps its notes in a `NOTES` [[task-drawer]], born only
when a note lands in it. Drawers sit after reqs and before logs. A checkbox
inside a drawer, under a note, in a fence, or in a quote is never a requirement.

On a managed Done, the successor card audits every Pending req once. Default /
Ctrl+X is Met (no write); Ctrl+Shift+X drops; Ctrl+Shift+T carries into its own
task; Space/Tab carries and pulls in as a [[successor-offer]]. Promotion maps
each outer req to a `## Tasks` row (nested reqs stay reqs) and notes plus
`NOTES` into `## Notes`.

Not a nested-`#task` subtask, a [[task-drawer]] entry, a GTD `#pre`/`#post`
checklist row, or a [[pomodoro]]. See `docs/task-requirements.md` and
[[decisions:task-reqs-are-met-with-their-task]].
