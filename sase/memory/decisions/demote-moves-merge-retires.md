---
keyword: Demote Moves, Merge Retires
summary: >-
  Demotion moves the task's words and IDs back to a requirement or note.
  Merging into a task leaves the IDs on the cancelled original.
metadata:
  status: accepted
  decided: 2026-12-27
---

**Applies to.** Task filing in bob-cli and the Bring back and Send cards
in desktop Obsidian.

**Claim.** `bob task demote` moves one eligible task and its children.
A carried `[>]` stub becomes a pending `[ ]` requirement again. An explicitly
selected plain link bullet becomes a note again. Links follow the IDs
([[decisions:nested-ids-are-obsidian-block-ids]]). A [[glossary:task-merge]]
into another task copies the work without live IDs and keeps the cancelled
source with its IDs and history.

Both cards use the same demotion planner in bob-cli. Bring back selects the
row with `--row`. On a task in Send, Alt+Enter selects the owner with
`--into` and Enter still merges. Demote and merge share the checks on the
source task and the code that places requirements. Demote also uses the
link repair from `bob task move`.

**Why.** A merge cannot undo a [[glossary:task-split]]. The stub would
still link to the cancelled task, and the owner would gain a second row
for the same work. Giving demotion its own shortcut keeps Enter predictable.
An old session link cannot change what that key does.

**Cost.** The preview lists each priority, schedule and type the task will
lose. Refusing every task with those fields would exclude most of the
backlog. A dependency in either direction blocks demotion. So does a
[[glossary:pomodoro]] link on any day, even a struck link in a finished
session, because recorded time belongs to a task. A merge may still work.

**Reopens when.** Requirements can carry task history or serve as targets
for planning and dependencies.

**Evidence.** `research:202612/nested_block_ids/nested_block_ids__final.md`,
approved plan `plan:202612/nested_block_ids.md`
(`dropped_fields = drop`, `pomodoro_links = any_day`), bob-cli `97863cafc`
and `04b1df0f3`, bob-plugins `b4bc37c6` and `caef84ee`, `docs/task-demote.md`
and `docs/task-merge.md`.
