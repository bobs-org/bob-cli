---
keyword: Area Note
---

A Bob vault Markdown file with frontmatter `type: "[[area]]"` for an ongoing sphere of
responsibility with no end state, such as `cash`, `job`, or `dev`. Unlike a
[[project-note]], it has no `^prj` task and no done/canceled lifecycle, so Bob always
treats it as open. Its `parent` names the area it sits under (the vault root,
see [[root-card]], for a top-level area); sub-areas and projects point `parent` at the area (or, for a
sub-project, the project) they belong to. Every `#task` belongs in exactly one area or
project note by residence, the file holding its checkbox line; a [[task-link]] or embed
elsewhere never moves it. Area notes hold the ongoing tasks, usually under `## Tasks`,
that belong to no finite project; the inboxes (`inbox`, `mac_inbox`, `gkeep_inbox`) are
area notes whose tasks await triage. The only exceptions are each daily note's templated `^gtd` task, [[event-task]] rows
under `## Events`, parked tasks stored in an area or project's [[idea-note]] (which
still belong to that owner; see [[decisions:idea-notes-share-one-home]]), and closed
tasks that `bob task archive` moved into `done/`; move any other stray task with
Ctrl+Shift+M.
Root-level area notes are `@route` capture targets, and every area note gets the
per-note Ready cap and `## Tasks` status grouping. `offclock: true|false` sets the clock default for tasks on the root walk beneath it; `offclock_types` sets the clock off only for tasks whose effective type is listed. When both keys are present, `offclock_types` decides (see [[decisions:off-clock-note-defaults-filter-by-task-type]] and [[decisions:off-clock-follows-tag-then-note-default]]).
Each area or project also lists its descendant albums in a machine-owned `## Albums`
catalog maintained by `bob albums sync`, beside the `## Notebooks` catalog.
The vault root (see [[root-card]], never itself an area) lists the whole forest, and every area
with sub-areas lists its descendant areas, in a machine-owned, nested `## Areas` catalog
maintained by `bob areas sync`. An area may
also carry an optional one-line `summary:`, shown after its link in the catalog.
