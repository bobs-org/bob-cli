---
keyword: Bob Owns Recurring Occurrence Spawn
aliases:
  - recurring spawn ownership
  - recurring occurrence planner
summary: >-
  Bob's managed close paths own recurring occurrence spawn, carry each eligible
  recipe, retain the closed occurrence's record, and chain selected occurrences.
metadata:
  status: accepted
  decided: 2026-12-16
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and vault task notes.

**Claim.** Bob owns the spawn of every recurring occurrence closed through a managed
path. Tasks recurrence grammar stays verbatim on disk; Bob parses it and plans the next
dates, then writes the next task and routes its anatomy by role. Eligible reqs, named
drawers other than Notes, and open subtasks form the traveling [[glossary:recipe]].
Notes, logs, wires, relations, closed subtasks, one-time reqs, and skipped-step stubs
remain as the closed occurrence's [[glossary:record]]. Under `recur.auto_link=smart`,
non-checklist occurrences chain, while checklist occurrences chain only when the
closed row left a record or has an authored ID. The reserved inert relation pair is
`recurred from` / `recurred to`; a linked series forms an [[glossary:occurrence-chain]].
The chain is not a dependency, Task Link, or successor offer.

This record supersedes in part [[decisions:recurring-occurrences-walk-when-due]]:
its RECURRING tier, no-stamp rule, and walk answers remain in force, but a recurring
row does not leave the walk by asking Obsidian Tasks to cancel or spawn it. Managed
Done, Skip, and Stop writes go through Bob's occurrence planner.

**Why.** Obsidian Tasks does not carry task children into the next occurrence, and its
cancel status does not create the next occurrence. Patching the row after Tasks closes
it cannot give capture, linked closes, and editor gestures one shared result. Bob's
planner can preserve the existing Tasks syntax while moving work, retaining history,
and adding an inert link in one guarded write. Role-based routing keeps standing
instructions without copying old notes, logs, or completed dependencies forward.

Rejected alternatives:

- **Let Tasks own the spawn.** It leaves the recipe on the closed task and cannot
  provide one shared close contract to Bob's other surfaces.
- **Copy every child.** Logs, wires, completed requirements, and satisfied dependencies
  would repeat on later occurrences.
- **Link every occurrence.** Bare checklist rows would create thousands of low-value
  IDs and links; smart scope links checklist occurrences only when they retain useful
  history or an authored ID.
- **Keep a hidden series or template object.** It duplicates the task body and adds a
  second source of truth for edits.

Evidence: `plan:202612/recurring_task_continuity.md` (accepted A1–A3, routing table,
and managed planner contract); bead `bob-cli-105.7` (`js_twin` API and planner twin);
bob-cli `src/native/task_recur/` and the shared `tests/fixtures/task_recur/` vectors.

**Cost.** Bob maintains the Rust planner and the ledger-tools JavaScript twin against
shared vectors, and every managed close surface must use the guarded planner. Raw
checkbox edits outside those paths remain unowned until the recurring-recipe backstop
reports them.

**Reopens when.** The user changes which surface owns occurrence creation, or Obsidian
Tasks provides an atomic spawn that preserves the same anatomy and chain contract on
every managed path.

Links [[decisions:recurring-occurrences-walk-when-due]], [[decisions:task-block-anatomy]],
[[decisions:task-reqs-are-met-with-their-task]], and
[[decisions:drawers-keep-their-names]].
