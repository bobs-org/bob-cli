---
keyword: Task Lines Carry Their Birth And Close Minutes
aliases:
  - task birth and close minutes
  - created_at and closed_at companions
  - task instants
summary:
  "A #task line records its birth and close minute in optional Bob-owned
  [created_at::] / [closed_at::] companions beside Tasks' date-only fields;
  Bob writes a minute only when it witnesses the moment, and a plain note
  filed in the recorded birth minute is unstamped."
metadata:
  status: superseded-in-part
  superseded_by: decisions:requirements-carry-their-birth-minute
  decided: 2026-12-14
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and the vault.

**Claim.** `[created::]`, `[completion::]`, and `[cancelled::]` stay
`YYYY-MM-DD` forever. A `#task` line may also carry
`[created_at:: YYYY-MM-DDTHH:MM]` and one `[closed_at:: YYYY-MM-DDTHH:MM]`
(Done and Cancelled share it), local wall-clock minutes placed left of the
whole Tasks suffix. Bob writes a minute only when the write is the moment
(one clock per gesture, on its partner date's day) or an authoritative
source reports it (Google Keep's own instant); everything else, including
sync reconstructions and recurring births, is date-only. Nothing is
backfilled, and a companion whose date disagrees with its partner is
ignored and flagged, never trusted. Date marks show today's minute
(`+ 19:15`, `✓ 19:42`). A plain note a person files on an existing task in
exactly the recorded birth minute keeps no automatic stamp; a missing
minute, any other minute, a backdate, or an agent signer keeps the stamp.

**Why.** Bryan's task asking Bob to store every task's creation time, show
it on the create mark, use it to decide note stamps, and store completion
time too; the swarm research verdict that a datetime inside a Tasks date
field blinds Tasks' end-anchored parser and is cloned by recurrence; and
the epic's reviewed decisions (`value_shape = datetime`,
`close_keys = one_key`, `note_gate_grace = strict`).

Evidence: `plan:202612/task_birth_close_minutes.md`;
`research:202612/task_birth_close_minutes/task_birth_close_minutes__final.md`;
epic `bob-cli-y6`; `docs/task-instants.md`.

Rejected alternatives:

- **A time inside the Tasks date fields.** Tasks stops parsing and
  recurrence copies the lie.
- **A bare `HH:MM` companion.** A hand-edited date would silently re-attach
  the time.
- **Separate `completed_at` / `cancelled_at`, or Done-only minutes.** More
  keys, or blank-reason cancels keep losing their minute.
- **A one-minute grace on the note gate.** It hides genuinely later notes;
  the written-with-its-task exemption already covers minute rollovers.
- **Backfilling from files, git, or logs.** Invented precision.

**Cost.** About 33 more source characters per companion, a mixed
history of timed and date-only lines, and closes made by a raw Tasks
checkbox click (no Bob code) that record no minute.

**Reopens when.** Obsidian Tasks reads datetimes natively, or a measured
week shows most closes bypass Bob and lack `closed_at`.

Links [[decisions/task-log-entries-are-stamped-at-write]],
[[decisions/task-block-anatomy]], [[glossary:note-bullet]].

`created_at` is no longer `#task`-only: requirements carry it too, in a
narrower req mode; see [[decisions:requirements-carry-their-birth-minute]].
