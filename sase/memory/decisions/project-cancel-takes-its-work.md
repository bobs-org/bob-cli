---
metadata:
  domain: project
summary: >-
  Canceling an open ^prj takes its open resident tasks and open sub-projects with
  it, each logging a 📁 Cancel Log entry; reopening restores every untouched row.
---
aka project cancel cascade, live project cancellation

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, vault.

**Claim.** Canceling a project cancels its open work with it, and each task says so;
reopening the project brings that work back as it was, unless the user has since given
the task their own reason.

- **Members.** Every open `#task` resident in the project note at any depth (other than
  `^prj`), plus the open `^prj` of each direct child project under the scalar `parent:`
  tree ([[decisions:subprojects-inherit-project-blocking]]); each child's residents
  follow through the child's own edge in the same pass.
- **Cascade.** Each member becomes `[-]` with `[cancelled::]` taken from one shared
  stamp ([[decisions:task-log-entries-are-stamped-at-write]]) and one Bob-owned Cancel
  Log entry, `📁 project canceled` on residents or `📁 parent project canceled` on a
  child `^prj`, with a `· was Next` / `· was In Progress` lane tail
  ([[decisions:task-lanes-are-sticky]]). The entry is an ordinary Cancel Log row
  ([[decisions:task-block-anatomy]]). Today's Pomodoro links are pruned; outside
  dependents recover as for any cancel
  ([[decisions:unblocked-tasks-resurface-as-ticklers]]).
- **Fire once, restore always.** The cascade fires once, on the `^prj` `[-]` versus
  frontmatter `status:` edge. Restore is an invariant on every `bob projects sync`: a
  row whose newest Cancel Log entry is still the pristine cascade entry reopens when its
  named project is open, gets its lane back, and has Blocked (and `#prj_is_blocked`)
  re-derived with reconcile's predicates; restore never writes `[unblocked::]`.
- **One authority.** bob-cli owns the only planner. `bob projects sync` is the backstop,
  `bob projects cancel|reopen` are the gestures, Rust writers (capture cancel labels,
  offer verdicts, `bob task relate`) settle after their own commit, and desktop plugins
  delegate through bob-ledger-tools `api.projectLifecycle`. A failed settle keeps the
  gesture and points at `bob projects sync`.
- Done on `^prj` never cascades. `bob task merge` refuses an open `^prj` while its
  project still has open residents or open sub-projects.

Contract details (grammar, pristine rule, refusals, who writes what) live in
`docs/projects.md` _Cancelling a project_.

**Why.** Cancel used to reuse the Done recovery path: it stripped `#prj_is_blocked` and
unblocked the residents, which then came back as Ticklers, and Bryan had hand-canceled
every resident after every project cancel (8 projects). One Cancel Log entry is readable
in raw Markdown, names which project caused the cancel, and Bob already treats
untouched Bob-owned cancel entries as removable machine content.

Rejected alternatives:

- **A `#prj_is_canceled` tag.** A new vault-wide machine token needs a kicker to say
  why, and in a sub-project note a bare tag cannot name which ancestor caused it.
- **A managed provenance row.** A new anatomy kind is over-built when the Cancel Log
  grammar already carries the stamp, kind, link, and lane.
- **Continuous enforcement.** Re-canceling rescued children would fight the user; the
  house cancel rule is fire-once.
- **Same-note-only scope.** A canceled parent with live child projects is the same bug
  one level down.
- **Reconcile as the backstop.** Sync owns the `^prj` ↔ `status:` edge; reconcile
  cannot see the edge after sync flips it.
- **A JavaScript twin.** The cascade spans notes and restore is a whole-vault invariant;
  two engines held together by vectors would drift, and task-status-cycler has no
  bundle room for a planner.

**Cost.** The entry text is a machine contract: rewording it needs a migration that
still accepts the old shape. `bob projects sync` now writes task checkboxes. One cancel
can close many tasks across notes, and a failed settle leaves the work open until the
next sync.

**Reopens when.** Bryan wants per-task triage at cancel time (keep, move, or cancel
each resident); rescues in place become common enough that fire-once feels wrong; or
projects gain multiple parents.

Evidence: `plan:202612/project_cancel_takes_its_work`;
`research:202612/project_cancel_takes_its_work/project_cancel_takes_its_work__final.md`;
bob-cli `cbd68179` (planner), `e2e9705a` (sync), `73676be1` (guards), `b0cf3efb`
(commands), `55c2f49f` (writers); bob-plugins `abd6ffa9` (lifecycle API), `e98fe2db`
(Task Card), `11195e7a` (cycler); epic bead `bob-cli-ux`.
