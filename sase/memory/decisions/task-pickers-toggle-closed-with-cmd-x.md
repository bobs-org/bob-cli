---
keyword: Task Pickers Toggle Closed With Cmd X
aliases:
  - task picker scope
  - open closed task pickers
  - closed picker history
  - mod+x task picker
summary:
  Eligible task pickers start Open and toggle Closed with exact Mod+X; Depends On
  stays open-only.
metadata:
  scope: project
  status: superseded-in-part
  decided: 2026-12-21
  superseded_by: decisions:duplicate-inserts-a-checked-copy
---

*Accepted · project*

**Applies to.** bob-cli, bob-plugins, and Bob Mac Capture task pickers that can link
closed task history.

**Claim.** Eligible task pickers open in Open scope. One exact `⌘X` on macOS or
`Ctrl+X` elsewhere switches to Closed and the same chord switches back. The toggle
does not run on auto-repeat or while text composition is active. A non-collapsed
selection in the filter keeps the native Cut action. Open contains open tasks outside
`done/`; Closed contains every non-open task and every `done/` archive row. Scope
changes are explicit, session-local, and never happen because of typing or zero
matches. CURRENT rows show in both scopes, and a toggle never selects one. Closed
ordering keeps query score first, then visible rows before `#hide`, dated rows newest
first, witnessed close minute newest first, then note path and line. Scope chrome says
Closed / Open; Done and Cancelled stay visible as row status.

Eligible pickers are the Obsidian Task Card's Links to and Linked from, the Obsidian
`((` modal and prose bands, and Mac Capture's `/`, `((`, `~`, `~~`, and Pull-In `((`.
Every other task picker is open-only: Mac `&`, `*`, `:`, `^`, `!`, and `+`, and
Obsidian Depends on, Blocks, Pomodoro `((`, `[[note^^`, and the successor card.
Depends On pickers remain open-only because they model live blockers. A Closed
Linked-from picker offers only editable closed tasks; read-only `done/` and daily-note
sources are omitted.

**Why.** In the vault snapshot in
`plan:202612/task_picker_closed_scope.md`, 6,063 of 6,731 task lines are closed or
archived. A mixed-by-score picker lets historical twins outrank live tasks, but
24 authored LINKS edges point to closed tasks, so history needs to stay one deliberate
gesture away. Open by default keeps everyday results live; the toggle makes history
available without silently merging it. `Closed` accurately includes Cancelled rows,
and native Cut remains available when a filter selection exists.

Rejected alternatives:

- **Always mix by score.** Closed history can outrank live work and obscure the task
  the user meant to link.
- **Mix, but list open tasks first.** It fails whenever a closed task scores higher.
- **Cycle Open → Closed → All.** The user must count presses and read the state before
  trusting Return.
- **Type `is:closed` in the filter.** Query syntax collides with capture grammar,
  which bob-cli owns ([[decisions:mac-capture-is-a-thin-client]]).
- **Remember the last scope.** Open tasks would seem to be missing in the next session.
- **Merge Closed after an Open miss.** A zero match would change the result pool
  without a user gesture.
- **Call the scope Completed.** Cancelled tasks are not completed.
- **Toggle while filter text is selected.** That prevents the normal Cut action.
- **Add Closed scope to Depends On.** A closed prerequisite cannot block a task.
- **List disabled archived Linked-from rows.** They cannot receive a LINKS line and
  add thousands of read-only choices.

**Cost.** Eligible pickers keep per-session scope state, closed ordering and badge
logic, and an exact platform key chord. Clients must preserve the scope through their
own sub-stages and expose an accessible scope announcement.

**Reopens when.** A closed prerequisite can block a task; users need archived sources
to receive live LINKS lines; or the vault shows that Open-first hides a more common
legitimate task workflow.

Evidence: `research:202612/task_picker_closed_scope/task_picker_closed_scope__final.md`;
`plan:202612/task_picker_closed_scope.md`; epic `bob-cli-11y` and its accepted
decisions; bob-cli `c06fb5b2e`, `10e312a5a`; bob-plugins `6ff32a90`, `36acd181`,
`f146a96b`; bob-mac-capture `febc9e01`, `a830ce43`, `afc004b1`; `docs/capture.md`
("Task picker scope").

Links [[decisions:mac-capture-is-a-thin-client]],
[[decisions:capture-keystrokes-have-latency-budgets]],
[[decisions:task-lines-carry-birth-and-close-minutes]].

Superseded in part: only the closed list of eligible pickers. Mac Capture's Duplicate
card is eligible too; see [[decisions:duplicate-inserts-a-checked-copy]].
