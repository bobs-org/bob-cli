---
metadata:
  domain: project
summary: >-
  Explicit project cancellation cascades to its open work; Rust writers settle
  under the maintenance lock, and project merges require empty work first.
---
aka project cancel cascade, live project cancellation

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, vault.

**Claim.** An explicit live cancel of an open `^prj` takes the project's open
resident tasks and open child projects with it. Rust writers record the
gesture, then run the existing project lifecycle settle under the maintenance
lock. Residents are not individually recovered by the gesture; open external
dependents still recover under
[[decisions:unblocked-tasks-resurface-as-ticklers]], and successor selection
continues to follow [[decisions:unblocked-tasks-are-offered]]. A failed settle
leaves the cancel gesture in place and directs the user to `bob projects sync`.
Done on `^prj` remains root-only. `bob task merge` refuses an open project
anchor while it owns open residents or direct open child projects, so the
project cannot be separated from work it is about to take with it.

**Why.** A canceled project should not leave its resident work appearing
active. The project lifecycle engine already owns recursive cancel and
restore behavior, so capture labels, offer verdicts, and `bob task relate` can
share one settle path instead of implementing their own tree edits. The
project note's `## Projects` catalog supplies the direct child count for the
cancel copy; the project tree and inherited blocking continue to follow
[[decisions:subprojects-inherit-project-blocking]].

Rejected alternatives:

- **Keep project residents open on cancel.** This separates the visible
  project outcome from the work it owns and leaves cancellation semantics
  different from the lifecycle cascade.
- **Recover residents blocked only by `^prj`.** Residents belong to the
  canceled project and should be settled with it; only dependents outside the
  project use ordinary recovery.
- **Move an open project anchor with its residents.** A project should be
  canceled first or its tasks moved out before the project anchor is merged.
- **Duplicate project-tree cancellation in each writer.** Separate cascade
  implementations would drift from the project's restore and provenance
  rules.

**Cost.** One cancel can close many tasks and child projects, producing the
same lifecycle log and restore metadata as `bob projects sync`. A failed
settle can leave the project gesture canceled while owned work is still open
until the user runs sync. The merge guard can require users to move or cancel
work before merging a project task.

**Reopens when.** Project cancellation stops using the existing lifecycle
cascade, project membership stops following the scalar `parent:` tree and
`## Projects` catalog, or a replacement model can preserve project ownership
and restoration while allowing residents to remain open.

Evidence: `plan:202612/project_cancel_takes_its_work`; phase bead
`bob-cli-ux.5`; `docs/projects.md`; `docs/task-relations.md`.
