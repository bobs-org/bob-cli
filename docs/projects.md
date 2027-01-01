# Project Task Sync

`bob projects` manages Bob project notes through one completion-criteria task
anchored with `^prj`. Typical CLI order:

1. `bob projects list` — inspect the vault
2. `bob projects sync --dry-run` — preview reconciliation
3. `bob projects sync` — apply it
4. `bob task reconcile` (formerly `bob task-status-hooks`, still accepted)
   — derive `[?]` Blocked markers for any schedules just written

`sync` writes `#hide`, `## Projects` catalogs, and inline `[scheduled::]`
fields, hoists leftover frontmatter `scheduled` onto `^prj`, and inserts a
blank line when `^prj` sits flush against the property card. It does
not change checkboxes. The Bob Navigation
Hotkeys Task Card in Obsidian can write schedules or priorities and reconcile
Blocked in one editor transaction; those gestures are not part of the CLI
command. See [Task Card](#task-card) and
[Scheduling from the `^prj` task](#scheduling-from-the-prj-task).

This mirrors the `bob ref` `^ref` convention for `[[ref]]` notes: the
task line is the interaction point, and the command reconciles frontmatter from
that task instead of asking users to edit machine-facing metadata directly.
For scheduled project syncs after intake steps, see the
[`bob tick` contract](tick.md).

## Contents

- [Commands](#commands)
- [JSON report](#json-report)
- [Project notes](#project-notes)
- [Agent instructions (`agent_instructions`)](#agent-instructions-agent_instructions)
- [External names (`project_name_aliases`)](#external-names-project_name_aliases)
- [The `^prj` task](#the-prj-task)
- [Sync rules](#sync-rules)
- [Projects catalogs](#projects-catalogs)
- [Task Card](#task-card)
- [Scheduling from the `^prj` task](#scheduling-from-the-prj-task)
- [Priority property and scheduled rolls](#priority-property-and-scheduled-rolls)
- [Priority marks](#priority-marks)
- [Recommended roll and priority decay](#recommended-roll-and-priority-decay)
- [Schedule-log reason prompt](#schedule-log-reason-prompt)
- [Scheduling Work Log prompt](#scheduling-work-log-prompt)
- [Deferring a task prunes it from today's open Pomodoros](#deferring-a-task-prunes-it-from-todays-open-pomodoros)
- [Cancelling a task](#cancelling-a-task)
- [Cancelling a project](#cancelling-a-project)
- [Inbox routing](#inbox-routing)
- [Warnings](#warnings)
- [Examples](#examples)

## Commands

```bash
bob projects list [-b|--bob-dir DIR] [-f|--format human|json]
bob projects sync [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-o|--offline]
bob projects cancel PROJECT [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-o|--offline] [-r|--reason REASON]
bob projects reopen PROJECT [-A|--agent-todos DIGEST] [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-o|--offline]
```

`list` is read-only. It scans project notes, validates project scheduling,
prints frontmatter status, open `#task` count, dashboard-visible task count,
and the current `^prj` state. Human output adds one repair footer when a
generated Projects catalog is missing or stale. Damaged catalogs make the
command exit 1. See [JSON report](#json-report).

`sync` composes project-cancel cascades and restores with lifecycle edits and
the generated `## Projects` catalog and installs one combined postimage per
changed note through the shared host-catalog transaction. It prints lifecycle
and catalog events, one colored unified diff per changed path on dry runs,
then a summary. `-f json` prints one JSON document (`schema_version: 1`, `ok`,
`command: "sync"`, `dry_run`, `next_boundary`, `changed`, `changes` with
dry-run diffs, `events`, `catalogs`, `findings`, `commit`, `sync`, `warnings`,
plus `error` on failure). `events` adds `cascade_canceled`,
`cascade_restored`, and `cascade_cleared` alongside the lifecycle and catalog
events; a refused tree adds a `project_cancel_refused` warning and exits 1.
`-o/--offline` skips the vault-git pre- and post-sync for plugin settles; it
still takes the lock, requires a Git worktree, and commits locally.
`next_boundary` is the earliest future Bob-local midnight when a project or
task schedule can change the sync result, serialized as an RFC 3339 timestamp;
it is `null` when no future schedule can change the result. The `error` object
carries additive `kind: "network"` when the vault remote was unreachable (the
hint then reads `the vault remote is unreachable; the next run retries`).
Per-file errors are reported without stopping healthy hosts, and the command
exits 1 on scan errors, damaged catalogs, or transaction failures.

`cancel` edits the project's `^prj` line (`[-]` with `[cancelled::]` and its
`[closed_at::]` minute from the run stamp, plus the `-r` reason in the
`^prj`'s own Cancel Log when given),
then runs the same pipeline — cascade, restore invariant, lifecycle flips,
generated catalogs — as one guarded transaction with one scoped commit
`projects: cancel P with N tasks` (`-f json` reports `command: "cancel"`,
`project {name, path, from, to}`, `stamp`, `cascade {tasks, in_progress,
next, subprojects[], notes, rows[]}`, `pomodoro_links_removed`,
`dependents_unblocked`, `refusal`, `write_images` in `bob task relate`'s
`{path, before_sha256, after_sha256}` shape, `commit`, and `warnings`).
`reopen` opens the `^prj` line (stripping `[cancelled::]` / `[completion::]`
with their `[closed_at::]` minute and deriving its Blocked state) and commits
`projects: reopen P, restoring N tasks` with a `restore {tasks,
still_blocked, rows[]}` report. `PROJECT` is a vault-relative path or a
unique note stem; anything else (unknown, ambiguous, non-project, missing or
unusable `^prj`, cancel from Done, or a refused cascade) refuses with an
actionable message, writes nothing, and exits 1. An already-canceled `^prj`
(respectively an already-open one) is a no-op with exit 0. `--dry-run` plans
the identical pipeline and returns the full JSON as the authoritative preview.
When a planned gesture fails its checks or its write, the JSON also carries
`error {stage, code, message, hint}`.

`reopen` asks before it makes the project's own task a live request again: when
the `^prj` line carries a live `#agent` tag and has a [TODO](task-todos.md), a dry
run prints the card and adds `agent_todo` to its JSON. The real run then writes
and commits nothing and exits 1 with
`refusal.code: "agent_todo_confirmation_required"` unless `-A` gives that digest
([Asking from a command](task-todos.md#confirm)). TODOs elsewhere in the note, and
tagged tasks that the reopen restores along with the project, never ask. While an
agent signature resolves, `error.code: "agent_request_refused"` comes first.

See [Cancelling a project](#cancelling-a-project) for the cascade contract.

## JSON report

`bob projects list -f json` prints a `schema_version: 1` envelope with `ok`,
`command: "list"`, the effective `today`, `projects`, `catalogs`, `findings`,
and `counts`.

Each project reports its frontmatter `status`, effective catalog `state`,
cleaned `criterion`, resolved `parent`, direct `children`, `closed_on`, an
optional `closed_at` minute when the `^prj` line carries a valid one
([Task minutes](task-instants.md#json)), `prj` line details, nullable `blocked` reason, additive `contract_issues`, and
`tasks` counts (`open`, `shown`, `today`), which include tasks parked in its
[idea note](idea-notes.md#when-the-project-ends). The state is `open`, `scheduled`,
`blocked`, `warning`, `done`, or `canceled`. A scheduled reason is
`{kind: "scheduled", date}`; dependency blocking is
`{kind: "dependency", waits_on}`; inherited blocking is
`{kind: "inherited"}`. Other projects report `blocked: null`. `tasks.today` is
null when today's daily note is missing or unreadable. `contract_issues[]`
carries setting lint (`note_offclock_shadowed`, `area_color_invalid`, …) for
the Project Card foot; catalog codes stay on `findings`. See
[Settings contract](props.md#settings-contract).

Catalogs report host identity, `kind`, `state` (`current`, `missing`, `stale`,
or `damaged`), expected row counts, and per-host `issues`. `findings` combines
project scan errors with catalog issues. Missing and stale catalogs are warnings;
a damaged catalog is an error, makes `ok` false, and exits 1.

## Project Notes

A project note is any Markdown file in the vault whose frontmatter has:

```yaml
type: "[[project]]"
```

Bare `type: [[project]]` is accepted too. The scan skips `done/`, `.git/`,
`.obsidian/`, `_templates/`, and `_generated/`.

The canonical note head puts one blank line between the closing frontmatter
fence (the Project Card) and the `^prj` task:

```markdown
---
type: "[[project]]"
status: wip
---

- [ ] #task #prj <completion criteria> #hide ^prj
```

`sync` also reads an optional `parent` frontmatter field when it is an Obsidian
wikilink, such as `parent: "[[Parent Project]]"`.

A project note may also set optional `root: true` in its frontmatter. It
makes the note its own root parent for Stats grouping, instead of folding
into the top-level project above it. See
[R2 — Root parent](pomodoro-homes.md#r2-root-parent).

### Leaf projects

A **leaf project** is a project note that is not its own root parent: a
sub-project at any depth whose `parent` walk meets another project
before any area note, and that does not set `root: true` itself. A
top-level project, a `root: true` project, and an orphan project
(nothing above it) are roots, never leaves. "Leaf" names the reporting
role, not tree position: a leaf project may have sub-projects of its
own. Leafness is derived from the note tree at gesture time, never
stored, and a task's `[root::]` field never changes it. A root project
is never a leaf, so it never gets keep-moving offers. Closing the task
behind a leaf project's last live Task Link in today's Pomodoros offers
the project's ready tasks as keep-moving successor offers, which are
never dependents. See
[Keep-moving offers](task-dependencies.md#1215-keep-moving-offers-leaf-projects).

## Agent Instructions (`agent_instructions`)

A project note can tell agents what to do on every task in it, and in the
sub-projects and notebooks beneath it:

```yaml
agent_instructions:
  - "Explore the bob-cli and sase-bob repos before you plan."
```

A task inherits from every area and project above it. The nearest note wins a
conflict, so a project can refine what its area says. A bead keeps the
instructions it was drafted with, and the text may be published with it. See
[Agent instructions](agents.md#agent-instructions) for the accepted values and
for when a repository's memory, a SASE block, or the task's own notes fit
better.

## External Names (`project_name_aliases`)

An area or project note can answer to more than its file stem. Add a
`project_name_aliases` frontmatter list with the external names that should
resolve to the note, in flow or block form:

```yaml
project_name_aliases: ["bob-cli"]
```

```yaml
project_name_aliases:
  - bob-cli
```

`bob capture-targets` reports each note's aliases (`project_name_aliases`
in JSON, `aka bob-cli` in human output), and `bob ref create -P` resolves
them: `-P bob-cli` files under `bob.md` and stores the canonical route
`bob` in the marker. Matching is case-insensitive; `-` and `_` are
different characters, and resolution is never fuzzy when mutating — a
near miss is a hint, not a match. An exact stem always wins over an alias;
two notes claiming one alias is an ambiguity error naming both, and an
alias equal to another note's stem is shadowed by that stem. Empty and
non-string entries are ignored with a warning, visible with
`bob capture-targets -v` alongside the duplicate and shadow warnings.

Project scheduling lives on the `^prj` task as an inline Dataview field:

```markdown
- [ ] #task #prj Ship the project outcome! [scheduled:: 2026-07-16] #hide ^prj
```

Leftover YAML `scheduled: 2026-07-16` (quoted values such as
`scheduled: "2026-07-16"` included) is still scanned: `bob projects sync`
hoists a valid leftover date onto `^prj` — frontmatter wins when both exist —
and deletes only that YAML key. Terminal projects are left alone. The value
must be exactly `YYYY-MM-DD` and must be a real calendar date. Empty values,
timestamps, shortened dates, and impossible dates such as `2026-02-30` are
per-file scan errors for both `list` and `sync`. `sync` leaves a project with an
invalid schedule untouched and continues processing other project files.

## The `^prj` Task

Each active project should contain one task line like:

```markdown
- [ ] #task #prj Ship the project outcome! #hide ^prj
```

The trailing block id must be exactly `^prj`. The `#prj` tag immediately after
`#task` marks this as the machine-managed project lifecycle task so Obsidian
task views can tell it apart from ordinary follow-up tasks; it is additive, and
legacy lines without `#prj` are still recognized. Multiple `^prj` tasks or a
`^prj` line that is not a valid `#task` checkbox are per-file errors.
Obsidian renders `#prj` and `#hide` as icon marks per
[`docs/task-tag-marks.md`](task-tag-marks.md). A book project's `^prj` also
carries `#ref` and is its book's only reading task; its residents are
chained `#chapter` tasks (see [Books as chaptered projects](books.md)).

Capture into the project note through its `^prj` task with a `#drawer`
selector (`note text @proj+prj#notes`): the selector resolves against
the note's eligible `##` sections by the task-drawer key rules, appending the
entry after the section's last nonblank line and creating a missing section as
`## Title` at the end of the note. Structural headings (Tasks, the
status-group titles, Pomodoros, Events, and Highlights) are never drawers.

When a capture creates a new project note, a first-level whole-bold container
such as `- **API Design**` with nested notes becomes a `## API Design` section.
The title keeps its authored spelling. Plain uppercase section bullets remain ordinary content.

The same `^prj` line doubles as the project's freshness tracker: while
sync leaves it visible (no `#hide`), the morning review reminds Bryan
to replenish it on its tracker cadence (`project_interval` when set,
otherwise the normal Ready interval chain; see
[`docs/freshness.md`](freshness.md) §4, "Tracking review"), unless it
is also a PRE/POST checklist row. Review is gated by sync's `#hide`,
not a separate predicate.

Task statuses follow the Tasks plugin convention:

```text
[ ]  open
[/]  open
[*]  open
[x]  done
[X]  done
[-]  canceled
```

A `^prj` task may own [task requirements](task-requirements.md): they are the
project's completion criteria.

## Sync Rules

`bob projects sync` applies these rules:

- `[x]` or `[X]` on the `^prj` task sets frontmatter `status: done`.
  Done never cascades; open residents stay open.
- `[-]` on the `^prj` task sets frontmatter `status: canceled` and cascades
  to its open work in the same run; see
  [Cancelling a project](#cancelling-a-project). This is a `!` break from the
  old "open residents stay open" cancel contract.
- An open `^prj` task on a terminal project, `status: done` or
  `status: canceled`, reopens it to `status: wip`. Open `^prj` tasks on `wip` or
  other non-terminal projects leave the status unchanged. `status: waiting` is
  retired; use the `^prj` task's schedule or dependencies to hold a project.
- Tasks parked in the project's [idea note](idea-notes.md#when-the-project-ends)
  count as its open tasks in the `#hide` rules here.
- Active projects with zero non-hidden open tasks and no open sub-projects
  have `#hide` removed from their open `^prj` task so they surface in
  `dash.md`'s Tasks section.
- Close gestures that empty a project remove `#hide` at once and may
  link `^prj` as Next (`docs/task-dependencies.md` §12.10). They use the
  same surface predicate through one shared helper (recognition,
  plannability, schedule, and the recounted effective-unhidden count),
  except child membership comes from the Projects catalog, with legacy
  marker fallback, rather than child notes' `parent:`. Closing a sub-project's `^prj` that leaves its
  parent with no open work pulls the parent's `^prj` in as Next
  (§12.10 trigger (c)). Sync agrees with that state: a later run reports no
  change for that project.
- Active projects with non-hidden open tasks or open sub-projects get
  `#hide` added back to their open `^prj` task immediately before `^prj`.
- A valid project date `P` on `^prj` (`[scheduled:: P]`, or leftover
  frontmatter `scheduled: P` that this run hoists) overrides surfacing only
  when it is in the future. Every ordinary task with an open marker (`[ ]`,
  `[*]`, `[/]`, or `[?]`) receives `[scheduled:: P]`, unless its one
  existing square-bracket or parenthesized `scheduled` field is a valid
  date equal to or later than `P`. Missing, malformed, and earlier
  values are written in the canonical square-bracket form. Emoji Tasks
  dates such as `⏳ 2026-08-01` are not inline Dataview fields and are
  not considered. On a today/past date — or with no project date at all
  — the normal surfacing rule below applies.
- Ordinary tasks lose all whole-token `#hide` tags at every checkbox status;
  near-matches such as `#hidden` and `#hideaway` remain. An ordinary task with
  multiple `scheduled` fields is left completely unchanged and reported as a
  non-fatal warning. Done, canceled, and unknown/custom-status tasks otherwise
  receive no schedule field.
- The `^prj` lifecycle task holds the project date as inline
  `[scheduled:: P]`. A future project date forces exactly one `#hide` on it.
  `#hide` therefore remains the lifecycle surfacing mechanism for `^prj`,
  not for scheduled ordinary tasks.
- Leftover frontmatter `scheduled` on a non-terminal project is written onto
  `^prj` (replacing any existing inline date; frontmatter wins) and the YAML
  key is deleted, but only when `^prj` is open. Unrelated YAML, CRLF, and the
  final-newline state stay byte-identical. A missing `^prj` leaves the key in
  place and reports the `cannot hoist leftover scheduled onto ^prj` warning.
  A malformed or duplicate `^prj` is a project issue and makes sync exit 1;
  terminal projects are skipped silently. The hoist counts as a `--dry-run`
  change and is reported as `N schedules hoisted`.
- Invalid or duplicate inline `[scheduled::]` on `^prj` is reported the same
  way as leftover frontmatter `scheduled` (multiple or invalid calendar
  dates). `bob projects list` and `bob projects sync` both surface the issue,
  and sync leaves that file untouched.
- Schedule propagation applies only to non-terminal projects. It preserves
  list markers, indentation, descriptions, other inline fields, trailing block
  IDs, CRLF line endings, and unrelated tags. Frontmatter, fenced examples,
  non-task lines, and checkbox-like prose are ignored. `BOB_NOW` overrides the
  local date boundary for deterministic previews and tests; repeated syncs are
  idempotent.
- When the first line after the closing frontmatter `---` is the note's `^prj`
  task, sync inserts exactly one blank line between them. It never removes or
  collapses blank lines, and it leaves notes where other content (an H1, a nav
  line, prose) sits between the fence and `^prj`. The inserted line ending
  matches the closing fence (`\r\n` on CRLF notes). BOM, YAML, the `^prj`
  line, and the final-newline state stay byte-identical. Dry runs report
  `would add blank line above ^prj`; live runs report
  `added blank line above ^prj`, both with reason `property card spacing`.
  The summary appends `N ^prj lines spaced` when the count is nonzero.
  Repeated syncs are idempotent. This applies at every project status.

For a valid project date `P`, the ordinary-task contract is:

| Task state | Result |
| --- | --- |
| Open, absent/malformed schedule or valid schedule before `P` | Set `[scheduled:: P]`; remove `#hide` |
| Open, one valid schedule on/after `P` | Keep that schedule; remove `#hide` |
| Open, multiple `scheduled` fields | Leave the line unchanged; warn |
| Done, canceled, or unknown/custom | Remove `#hide` only |
| `^prj`, `P` in the future | Force exactly one `#hide`; keep or write `[scheduled:: P]` |
| `^prj`, `P` due/past | Normal surfacing rule (rows above): remove `#hide` when there are no unhidden open tasks and no open sub-projects, add it back otherwise; keep the inline date |

### Projects catalogs

A Projects catalog is the generated list of direct child projects in an
area or project note's `## Projects` section.

- Hosts and membership: a host is any area or project note with at least one
  direct child project. A child scalar `parent:` resolves by exact
  vault-relative path, then unique case-insensitive basename; list-form,
  ambiguous, unresolved, and self parents produce no row. Depth is direct
  children only with no rollup, and `root: true` children still list. Area
  notes and terminal hosts maintain catalogs; empty hosts remove generated
  content while preserving authored heading prose.
- Row grammar: each row is `> - [glyph ]**[[link]]**[ — criterion]`, with closed
  rows indented under `> - **Closed**`. The leading glyph is the row state:
  none (open ready), 🗓️ (open scheduled later), ⛓️ (open blocked), ⚠️ (open
  unreadable lifecycle, text `no valid \`^prj\` task`), ✅ (done), ❌
  (canceled). Readers key on the glyph, never group membership. Links use the
  child stem, or `path-without-md|stem` when the stem alone is ambiguous.
  The criterion is the cleaned `^prj` description with tags, fields, dates,
  block IDs, Keep links, and Markdown openers stripped; the tail is omitted
  when empty, placeholder, or equal to the stem.
- Order: open rows first A–Z by filename without `.md`, ignoring case
  (path tie-break); then `**Closed**` newest first by closure date, undated
  last A–Z. Changes among open states keep
  that alphabetical position; closing or reopening moves the row between
  the open and Closed groups.
- Closed history is derived: every closed direct child appears. A hand-deleted
  closed row returns on the next sync.
- Warning children count as open: an otherwise empty parent with a warning row
  keeps its `^prj` hidden.
- First write: the block goes at the end of an existing `## Areas` section,
  else immediately before the first real H2, else at EOF, so section order
  never depends on which catalog came first. A host with no owned region but
  a real (unfenced, after frontmatter) `## Projects` heading adopts it: the
  first write adds only the callout at the end of that section and never
  duplicates the heading; the first such heading wins. Later writes patch
  only the callout, wherever it was moved.
- Ownership and damage: bob owns exactly the `> [!projects]` callout lines;
  Bryan owns the `## Projects` heading and every other byte. A malformed
  `> [!projects` opener refuses that host with `projects_catalog_damaged`,
  preserves the legacy subtree and damaged region exactly, and never rewrites
  by guessing. Legacy `🧩 **Sub-projects:**` marker lines retire into the
  catalog in the same combined postimage.
- Dry runs and install: `--dry-run` plans from one snapshot and prints
  lifecycle/catalog events plus one colored unified diff per changed path, then
  `dry run: N notes would change; nothing was written`. A real run takes the
  shared vault lock, pre-syncs, installs one combined postimage per note,
  verifies healthy catalogs are current and lifecycle edits settled, and makes
  one scoped commit `projects: sync lifecycles and catalogs (N notes)`.
  Damaged catalogs and scan errors make `ok: false` and exit 1 even when safe
  edits commit.
- Terminal projects, `status: done` or `status: canceled`, get no `^prj` line
  edits while their `^prj` task stays closed or missing. Reopening the `^prj`
  task makes the project active again in the same run, so the surfacing and
  `#hide` rules above apply from the reopened `wip` status.

`bob projects sync` writes task schedules but does not write checkbox markers.
`bob task reconcile` remains the single CLI owner of derived `[?]` Blocked
state: run it after `projects sync` to block future-scheduled tasks or recover
matured ones once no dependency or schedule reason remains. The dashboard
already excludes future schedules and Blocked tasks, so `dash.md` needs no
query change. These tasks now appear in `blocked.md`; that query also needs no
change. Derived Blocked status outranks Pomodoro promotion.

An open sub-project is another project note whose `parent` wikilink resolves by
the host-membership rule above and whose effective post-sync child state is
open (ready, scheduled, blocked, or warning). Blocking cascades to
sub-projects: while a project's `^prj` is blocked, every open task in its
descendant project notes is Blocked and tagged
(`docs/task-dependencies.md` §13). A child with terminal frontmatter but an
open `^prj` task counts as open in the same run, because the open task reopens
it to `wip`. Checked or canceled children do not keep the parent hidden;
warning children do. The catalog and `#hide` surfacing agree on the same
membership and open counts, so the writer and readers never disagree.

In `bob projects list`, the `SHOWN` column counts open, non-`^prj`, non-hidden
`#task` lines that are neither `[?]` nor validly scheduled later than the local
current date. The separate open non-hidden count still drives `^prj` surfacing,
so dependency-blocked tasks do not accidentally surface the lifecycle task.
An open `^prj` task with a `#hide` tag renders as `open`; an open `^prj` task
without a `#hide` tag renders as `on dash`.

When a project has no `status:` line and the `^prj` task is checked or canceled,
`sync` inserts `status: done` or `status: canceled` immediately after the
`type:` line.

The Bob Navigation Hotkeys "Create project note from task" command
(`<ctrl+shift+option+n`) transfers a valid `[scheduled:: YYYY-MM-DD]` source-task
field onto the new project's `^prj` task line and removes it from the completion
criteria. The date remains inline; conversion does not write schedule frontmatter.
Invalid or duplicate schedule fields stop creation with a focused notice. The
source task's managed Depends-On line moves to be the first child of `^prj`, with
same-note links rebased to the source note. An authored LINKS line and any frozen
MOVED record follow it as `^prj` children, with same-note links rebased the same way.
Generated BLOCKS and LINKED FROM mirrors and a legacy Sub-projects row are dropped,
never filed into `## Notes`; reconcile regenerates those mirrors on `^prj`. The
Depends-On line is not copied into `## Tasks`, and a legacy Sub-projects child is
skipped on reverse conversion. A blocked
source (`[?]`) is accepted and seeds a Ready project unless a carried open
prerequisite or a future inline date still blocks it. If the new project is
blocked, its open residents are tagged `#prj_is_blocked` and their live links
are removed from today's open Pomodoros. While blocked-reason marks
are on, a resident whose block mark is `prj` folds that tag pill to
zero width, since the chevron box already says the project is blocked
(`docs/blocked-marks.md`).

### Promotion links

**Create project note from task**, and its reversal on `^prj`, move links along
with the rows they point at, in every note.

- A link to the promoted task opens `<project>#^prj`. A link to any row nested
  under it (a requirement, a note, or a task) opens that same row in the
  project. Links between the moved rows, and from them to rows that stay behind,
  are repaired too.
- Reversing brings every one of those links back to its row in the parent. A
  plain link to the project note still stops the reversal, because the note goes
  away.
- A nested ID that the destination already uses, in any case, takes the next
  free number. Links follow, and the notice adds ` · ^qa is now ^qa-1`.
- Two rows with [the same ID](task-split.md#block-ids) refuse before anything is
  written: `Lines 8 and 9 both end in ^qa — rename one first`.

### Promotion successors

Promoting a task that is planned in today's Pomodoros always removes the source
task, never leaves a live Task Link on the new `^prj`, and offers the new
project's open tasks through the Successor Offer picker. See
[Successor offers](task-dependencies.md#12-successor-offers) for the shared
picker, KEYS, and PICK rule.

- **`^prj` never inherits a plan.** Every dedicated live link to the source,
  in today's or a later daily note's open Pomodoros, is consumed. History
  (struck links, links under closed entries, and prose) is rewritten
  one-to-one to `<project>#^prj`.
- **Successors are the new project's open tasks.** When the source had a live
  link today, those tasks are offered in the anchor's place. The picker title
  is `Promoted to project · pull in successors`; nothing is preselected and
  `Esc` means none. Only picked tasks are linked, raised to Next, given a
  block ID, and stamped fresh. The promotion still completes when nothing is
  picked.
- **Plan, choose, then reference.** The picker opens after the project note is
  created and seeded, but before anything links to it. Until the first ledger
  reference write, any failure trashes the created note and reports
  `…; nothing was promoted`.
- **No stale buffers.** The new note is created closed and opened only at the
  end with the cursor on `^prj`. Project-note writes go to disk and locate
  rows by identity, never by line number or editor text. The source note is
  written once: its inbound-link rewrites and the source-task removal share
  one `vault.process`. Generated BLOCKS and LINKED FROM lines that change
  during the gesture do not block that removal.

Offer rows enumerate the seeded project's open `#task` lines in document
order at any depth, except `^prj` and the template placeholder. Closed tasks
are excluded; `[?]` and future-scheduled rows are muted; `#hide` rows fold
into a hidden count; a child already live-linked today folds into an
already-planned count and its link is repointed. The anchor is the first
planned link in today's ledger order; picks take over its bullet and follow
as sibling bullets in row order. A Blocked project offers nothing: planned
links are consumed with no picker.

The notice keeps the existing `Created project …` first line. When the source
had planned links a second line reports the outcome, for example
`Next in BUILD: …`, `2 Next in BUILD: …`, `Removed the BUILD link · 2 project
tasks not pulled in`, `Removed the BUILD link · project is Blocked`, or
`Removed the BUILD link · no project tasks to pull in`, with
`· 1 not pulled in`, `· 1 more Pomodoro link removed`, and
`· couldn't link 1 (project note changed)` suffixes as applicable.

`bob capture` can create
the same kind of project note directly, with no Obsidian window open: see
[Project notes](capture.md#project-notes). Task bullets in that capture can
name their IDs with a trailing ` ^<id>`, or name them and link them into the
Pomodoro with a trailing ` :<id>`.

Capture's `@route:id@` is promotion at birth. It creates the same note, then
offers the new project's open tasks as successors of its `^prj` with the same
KEYS, numbering, and `-p` selection as the picker above, through the
[Successor offers](task-dependencies.md#12-successor-offers) contract
(`trigger: "project_created"`). Differences from nav promotion: there is no
source task or live link to take over, so picks are placed by task type or
`#name` rather than at an anchor; only open Ready, Next, and Pending rows are
offered (a blocked project, `[?]` rows, and the `^prj` are never offered or
linked, and `#hide` and explicit ` :` rows fold into counts); nothing links
without an explicit pick (`-p`), and a pick is written exactly like an authored
` :<id>` bullet, stamped fresh. See
[Offer a new project's tasks](capture.md#offer-a-new-projects-tasks).

In the `<ctrl+=>` child
note picker, future-scheduled projects show a `calendar-clock` chip immediately
before the status pill; its date comes from the child's `^prj` inline
`[scheduled::]` field, not project frontmatter. The chip says `Tomorrow`, `Jul 16`, or `Jul 16, 2027`
while its tooltip and accessible label expose the full date. Today, past,
missing, and invalid dates do not receive a chip. The compact `🗓️` in the
generated parent ledger represents the same future-only state without the
picker's labeled date chip.

Promotion moves the boundary one level. An outer pending requirement becomes
an open `## Tasks` row (`- [ ] #task … [created:: …]`); its descendant
requirements stay requirements and its direct notes follow the Notes rule
(filed into a `- **Notes**` drawer, or a reused `NOTES` header, when the new
row owns child requirements, kept loose otherwise). A dropped requirement
becomes a `[-]` row keeping its Cancel Log, a legacy `[x]` requirement becomes
an `[x]` row, and a carried `[>]` stub becomes a `## Notes` line verbatim.
A requirement's [task-note stamp](capture.md#task-note-stamps) is dropped from
its new title.
Loose notes and the Notes drawer merge into one `## Notes` section, even on
requirement-less tasks. The task's [answer](task-anatomy.md#answer) becomes a
`## Notes` bullet without its marker. A bold drawer becomes a `##` section that keeps its
authored title byte for byte (`API Design`, `C++ Notes`, `Q1: Goals`, `Café`),
including an eligible empty drawer. Plain uppercase bullets remain tasks or
notes and do not create sections. Unmarked children — images and Gmail
links included — become `## Notes`, never `#task` rows. Managed link lines
(Depends-On, LINKS, BLOCKS, LINKED FROM, MOVED, and a legacy Sub-projects row)
are not unmarked children. A task with no
requirements promotes to an empty `## Tasks` with the notice `No requirements
to promote — Ctrl+] marks one`. The receipt reads `Promoted “{S}” · {t} tasks
· {n} notes`, and content the seed cannot convert still refuses losslessly
(`not_a_drawer_title`, `reserved`) without writing. Reversal of those sections
writes `- **Title**`, never uppercasing a bold title. See the
[task drawer contract](task-drawers.md) and the
[task requirements contract](task-requirements.md#8-promotion-moves-the-boundary-one-level)
for the full rule.

The same hotkey on a project note's `^prj` task restores that project as a
single task in the parent note's `## Tasks` section. Its inline `scheduled`
date stays on the restored task. The Depends-On line becomes the restored
task's first child, with links re-formed relative to the parent note. Ordinary
tasks, qualifying section bullets, and other `^prj` children — including
managed schedule and work logs — come back after it; a legacy Sub-projects
child and its subtree are omitted. A block ID is derived from the project note
name. Inbound `#^prj` links are repointed at the restored task and the project
note is moved to the trash. Content outside that expected format fails with a
notice and changes nothing.

A managed source-task log of either kind — schedule (`🗓️ **SCHEDULE LOG**`,
`**SCHEDULE LOG**`, or legacy `**Schedule log:**`) or work (`🛠️ **WORK LOG**`,
`**WORK LOG**`, or legacy `**Work log:**`) — moves with the source task
instead. It lands as a direct child of the new project's `^prj` task rather
than a new `## Tasks` task line, preserving its marker spelling and nested
entries, and keeping source order when both kinds are present. Later
`Space` and `Ctrl+Shift+Enter` edits on the `^prj` task continue
appending to the matching log.

### Task Card

`Space` in Vim normal mode (`bob-navigation-hotkeys:set-bullet-property`, palette
**Task card (set properties)**) always opens the Task Card. There is no plugin
setting, no activation date, and no filtered property list: the card is the
only surface. A `taskCard` value left in the plugin's saved data by the old
setting is ignored. Direct Depends-On-line, BLOCKS-line (`Space` or
`Ctrl+Shift+Alt+B` on the line), chip (including a BLOCKS row's ＋), palette
dependency, and decay Less often entries still skip the card and open their
stage. A commit
on the row the review walk just landed on advances the walk once to the next
remaining item.

| Gesture on the card | Outcome |
| --- | --- |
| `1`–`4` | Set that configured P-level and its frozen displayed date; extra configured levels get unique digits up to `9` |
| `0` | Clear priority to implicit P0; keep the scheduled date |
| `Ctrl+Enter` | Apply the cached recommendation (`Cmd+Enter` alias) |
| `Ctrl+R` | Regenerate recommendation and priority previews; no write |
| `Enter` | Open the selected action; Schedule is the default |
| `b` / Ctrl+Shift+B | Blocked by (the existing Depends on stage; the dependent is unlinked from today's open Pomodoros once it becomes Blocked; on `^prj` it also blocks, tags, and unlinks residents, per [§13.10](task-dependencies.md#1310-gestures-on-prj)). Ctrl+Shift+B is that same row in one chord. |
| ⇧B / Ctrl+Shift+Alt+B | Blocks… (reverse Depends on; see [task-dependencies.md §15](task-dependencies.md#15-the-blocks-stage-navigation-hotkeys)); the row shows open dependents and how many become Ready if this task is removed. |
| `f` | Review every (the existing Refresh stage) |
| `x` | Open the cancel-reason stage, or Skip or stop on a single recurring task; never cancel, skip, or stop on the key alone |
| `Alt+N` | Commit to Next or release to Ready |
| `Ctrl+D` | Delete the selected property (default selection is Schedule) |
| Backspace on empty / Back | Return to the card without writing |
| Escape, `q`, `Q` | Close and discard uncommitted state; `q` never closes while a text field is focused |
| `Ctrl+[` | Close from the card or any stage it opened, even from a focused date, reason, or Work summary field; nothing is written |

Any card gesture that writes closes the card. On a Next or Pending task, a
P-level or recommendation gesture first opens the Work summary stage (see
[Scheduling Work Log prompt](#scheduling-work-log-prompt)).

Same-level `2` on P2 is a deliberate re-pick that resets the roll streak.
`Ctrl+Enter` remains a roll that can advance the decay ladder. Custom list
properties stay in the More section; a More row opens that property's value
stage. Counted sessions name the N+1 scope and mixed values; Task Links say
`via Task Link` and name target notes. Cross-note Task Link writes do not undo
from the daily note with one Ctrl+Z.

Two visible differences from the old first screen: bare Enter on an
unprioritized task opens Schedule instead of committing the lane, and
`Ctrl+D` with default focus clears Schedule. Alt+N remains the fastest lane
gesture. Unbound keys do nothing: letters, `/`, and digits that do not map to
a configured P-level never open a list and never write.

**Scheduling input.** On the card's Schedule stage the date field accepts a
bare `N` days (`0` today, `1` tomorrow);
unsigned `Nd`, `Nw`, and `Nm`; weekday names `mon`…`sun` (the next occurrence
strictly after today); and the existing ISO, `M/D`, `M-D`, `+Nd/w/m`, and preset
forms. The preview row shows the weekday, ISO date, relative distance, and the
year at a year rollover. A complete date token followed by whitespace and text
is an inline reason (`3 waiting on API`). `Shift+Enter` skips the reason via
the blank-reason rule without skipping an applicable Work summary; otherwise
one combined Reason/Work summary review opens (see
[Schedule-log reason prompt](#schedule-log-reason-prompt)). Invalid, negative,
overflow, or ambiguous input never writes. Other date properties reached from
More use the strict parser: ISO, `M/D`, `M-D`, `+Nd/w/m`, and preset forms.

### Scheduling from the `^prj` task

With the cursor on a valid `#task ... ^prj` lifecycle task, Bob Navigation
Hotkeys' `Space` Task Card **Schedule** action writes canonical
`[scheduled:: YYYY-MM-DD]` on `^prj` and immediately propagates task-level
schedules. A future project date blocks every open resident, adds
`#prj_is_blocked`, and removes their live Task Links from today's open
Pomodoros, deleting entries left empty. A due date recovers residents with no
remaining block reason to a safely proven Ready, Next, or In Progress rank,
records `[unblocked::]`, and removes the project-blocked tag. The same recovery
applies when `Ctrl+D` deletes the date. `^prj` is stamped through the normal
freshness rule. A later task-owned schedule is preserved and remains Blocked.
When the vault snapshot cannot prove recovery, the property edit proceeds and
`[?]` is left for `bob task reconcile`. Other picker properties remain inline
Dataview fields on the task. `dependsOn` is not one of them: it is derived from the task's
Depends-On line (`docs/task-dependencies.md`), never written by hand. On
`^prj` that line is the project's prerequisites; while it or `^prj`'s
inline `scheduled` blocks the project, every open resident is Blocked. See
[task-dependencies.md §13](task-dependencies.md#13-project-dependencies).

Pressing `Ctrl+D` on the project-backed `scheduled` item removes the inline
date from `^prj`, removes inline schedules exactly equal to that project date
from ordinary open tasks, and reconciles their Blocked markers. Other
task-owned schedule values remain. The `^prj` `#hide` surfacing decision
remains owned by `bob projects sync`.

Removing or editing the `^prj` date outside `Ctrl+D` cannot identify which
task fields were propagated, so those fields remain. Prefer `Ctrl+D` when
unscheduling a project.

On a `^prj` lifecycle task, a schedule-log reason (see below) is written under
the `^prj` task's own bullet, alongside the project's other child content. It
is plain Markdown, not a Dataview field, so `bob projects sync` never reads or
touches it.

### Priority property and scheduled rolls

The same Task Card offers a `priority` property for ordinary tasks
and `^prj` lifecycle tasks. The picker shows P-level labels, but the Markdown
stores Obsidian Tasks' native priority names:

| Picker label | Written field         | Random `scheduled` window |
| ------------ | --------------------- | ------------------------- |
| `P1`         | `[priority:: high]`   | 2-7 days from today       |
| `P2`         | `[priority:: medium]` | 8-30 days from today      |
| `P3`         | `[priority:: low]`    | 31-90 days from today     |
| `P4`         | `[priority:: lowest]` | 91-365 days from today    |

The split is deliberate. With the vault's Dataview task format, `priority` is a
reserved Tasks key whose accepted values are `highest`, `high`, `medium`,
`low`, and `lowest`. Tasks parsers read trailing inline fields right-to-left and
stop at the first unrecognized field, so a literal `[priority:: P2]` at the end
of a task would also hide earlier `[scheduled:: ...]`, `[id:: ...]`, or
`[dependsOn:: ...]` fields from task queries and dependency handling.

A task with no priority field is implicit P0, the highest priority: do it now,
with no rolled date. The Task Card's `0` key clears the field and keeps the
scheduled date; there is no P0 row. Clearing priority does not remove or re-roll `scheduled`,
because the rolled date is treated as an explicit commitment once written.

Choosing P1, P2, P3, or P4 writes the priority and rolls a `scheduled` date
inside that level's configured window in one guarded edit. Counted sessions
(`N<Space>`) apply the same priority to each selected task while rolling
an independent scheduled date per task, and each generated schedule-log reason
records that task's own selected offset. On a `^prj` lifecycle task, priority
and the rolled date stay inline on `^prj`, using the same project schedule
propagation and blocking behavior as the Schedule action.

The write also records a `🗓️ **SCHEDULE LOG**` entry naming the priority
transition, the exact selected relative day, and the configured roll window,
without prompting:

```markdown
- [?] #task Ship the thing [priority:: medium] [scheduled:: 2026-09-02] ^ship
  - 🗓️ **SCHEDULE LOG**
    - _2026-08-13 → 2026-09-02_ — 🎲 P1 → P2 · in **20** (8–30) days
```

The bold number is the actual day offset selected for the scheduled date. The
parenthesized range is the configured priority window, and both endpoints are
shown even when they are equal.

See [Schedule-log reason prompt](#schedule-log-reason-prompt) for the full
deterministic-reason rules.

`bob capture <text> %p<N>` writes the same `[priority:: ...]` field and rolls
a date from the same configured window from the command line, reading the
same `~/.config/bob/config.yml` levels as the picker. `N` is the P-level key
(1-4 today), so `%p2` matches pressing `Space` then `2` on the Task
Card. Capture leaves the task's `[ ]` marker as written; `bob task reconcile`
is what later marks a future-scheduled task Blocked, not capture itself. A
rolled `%p<N>` also writes a `🗓️ **SCHEDULE LOG**` entry in the stamped form
(`*STAMP · DATE* — …`, always as a `P0 → <to>` transition since a brand-new
capture never has a previous priority field), where the stamp is the capture
run's write minute. Its JSON output keeps the same
`schedule_log` shape; only the rendered reason string and rendered line text
carry the bold exact offset. `%p<N> %s<N>` writes no entry, because the
explicit `%s<N>` wins the scheduled date and the roll never happens; see
[Schedule-log reason prompt](#schedule-log-reason-prompt).

After a priority write, the Obsidian notice shows the chosen P-level, the
`[priority:: ...]` field that landed, the rolled ISO date with weekday, and the
date's distance from today. Counted sessions show the rolled scheduled span and
relative span instead of a single date. The notice also includes chips for
status side effects such as Blocked marking, propagated project schedules,
removed `#hide` tags, recovered tasks, unchanged tasks, and ambiguous scheduled
fields.

When the `scheduled` date picker opens on a task that already has a configured
priority, it pins a priority roll suggestion above the normal date presets.
Press `Ctrl+R` in that date picker stage to re-roll the suggestion before
choosing it. In counted sessions, the suggestion appears only when every counted
task has the same configured priority. Choosing the suggestion writes
immediately with its own deterministic reason instead of prompting; see
[Schedule-log reason prompt](#schedule-log-reason-prompt).

### Priority marks

This section is the authoritative display contract for task priority
marks, in the style of `docs/freshness.md` §11. The JavaScript
mirror is `api.priorityMarks` (namespace v1, top-level api v3) in
bob-ledger-tools; its tests run the conformance vectors below
verbatim.

Every canonical `[priority:: …]` task field renders as one compact
signal-bar glyph that reads the priority at a glance, in Live
Preview, reading view, embeds, hover previews, Dataview task views,
and Tasks query results. The stored Markdown never changes, the
cursor reveals the raw field for editing, and broken priority fields
get a visible repair flag. The Task Card level strip and priority
notices reuse the mark through `api.priorityMarks` v1, so you learn
it where you pick a priority. The sibling date-marks contract lives
in `docs/date-marks.md`.

**Principles** (borrowed from the freshness mark). Display-only:
`[priority:: value]` stays the only stored form; nothing writes the
mark, and the Rust and Tasks semantics are unchanged. Shape carries
meaning; color whispers. Truthful or neutral: when the ladder config
is unknown, the tooltip omits P-labels instead of guessing.
Reversible: the cursor or a click reveals the raw field, source mode
shows raw text, a session toggle restores today's pills and emoji,
and without bob-ledger-tools the vault looks exactly as it does
today. One glyph definition shared by every surface.

**The glyph: a signal staircase.** Four rising, pill-ended bars sit
in a 16-unit box. Filled bars show the priority, and a faint track
shows the bars that are left — the same silhouette the nav priority
notice already uses through Lucide `signal-high`/`-medium`/`-low`/`-zero`
(4/3/2/1 filled positions for P1–P4), so the mapping is already
familiar. The fill drains as a task decays P1 → P4, echoing the
freshness lease ring that drains with age. The glyph is chosen by
**stored Tasks value**, not ladder position, so it stays robust
without config. Final geometry (viewBox `0 0 16 16`, black fills,
used as CSS masks): bars as `rect`s with `width 2.4` and `rx 1.2`
at `x 1.1 y 10 h 4`, `x 4.9 y 7 h 7`, `x 8.7 y 4 h 10`,
`x 12.5 y 1 h 13` (shared bottom at y 14); urgent is a rounded
square `x 1.5..14.5`, `y 1..14`, `rx 3.2`, with the `!` knocked out
(`fill-rule="evenodd"`: stem rect `x 7.05 y 3.2 w 1.9 h 5.6`, dot
circle `cx 8 cy 11.1 r 1.1`).

| Stored value | Default label | Glyph                          |
| ------------ | ------------- | ------------------------------ |
| `high`       | P1            | 4 of 4 bars filled             |
| `medium`     | P2            | 3 of 4                         |
| `low`        | P3            | 2 of 4                         |
| `lowest`     | P4            | 1 of 4                         |
| `highest`    | (off-ladder)  | urgent: solid rounded square with a knocked-out `!`, no track, same footprint |
| no field     | P0            | nothing: no field to replace, and P0 is the absence of deferral |

**Tones (monochrome by design).** Filled bars use `--text-muted`;
the track is the same ink at 26% (the freshness track opacity).
Urgent uses `--text-normal`, so its weight carries the emphasis. On
closed tasks (`x`, `X`, `-`) the ink is `--text-faint` at opacity
0.75, derived purely in CSS from the nearest `li.task-list-item` /
`.HyperMD-task-line` `[data-task]` ancestor, so it works on every
surface; closed wins over any per-level color. Per-level theme hooks
`--bob-priority-color-{highest,high,medium,low,lowest}` are unset by
default: a user snippet can tint levels without touching the plugin.
Metrics match `.bob-fresh-mark`: interface font at 0.8em,
inline-flex, padding `0.06em 0.14em`, margin `0 0.08em`, pill
radius, `vertical-align: 0.05em`, opacity 0.85; hover is opacity 1
plus a 10% ink capsule; the glyph box is 1.08em square;
`[data-fold-space="true"]` adds `margin-inline-start: 0.3em`;
transitions are disabled under `prefers-reduced-motion`.

**One glyph definition: CSS masks.** `styles.css` defines the SVG
data-URI custom properties `--bob-priority-glyph-track`,
`--bob-priority-glyph-fill-1` … `-4`, and
`--bob-priority-glyph-urgent` once, on `body`. A glyph host draws
the track with `::before` and the fill with `::after`, both
absolutely positioned, using `-webkit-mask-image` and `mask-image`
with `background-color` from the ink variable. There are two kinds
of glyph host: `.bob-priority-mark[data-priority="…"]
.bob-priority-mark-glyph`, emitted by the plugin's JS; and
`body.bob-priority-marks .plugin-tasks-list-item
.task-priority[data-task-priority="…"]`, which is CSS-only for Tasks
results — the inner emoji span is visually hidden (clip pattern, not
`display: none`) so screen readers keep it, and the host gets the
glyph box plus `margin-inline-start: 0.3em`. No JS touches Tasks'
DOM, so re-renders, sorting, and `hide priority` keep working.

**Eligibility.** A canonical field matches
`^[\[(] *priority:: *(highest|high|medium|low|lowest) *[\])]`: the
brackets must be a matching pair, the key exactly `priority`, the
value lowercase. In Live Preview the line must be a task line
(quote-aware), hold exactly one `/priority\s*::/gi` occurrence, and
not sit inside code; in rendered views a text node must hold exactly
one canonical occurrence, sit under an `li.task-list-item`, and not
sit inside `code`, `pre`, `.dataview.inline-field`,
`.bob-priority-mark`, or `.bob-fresh-mark`. Anything else is left
alone (a Dataview pill or raw text).

The mark always renders, including on Blocked rows whose box shows a
P1–P4 digit (`docs/blocked-marks.md`).

**Repair flag.** While marks are on, any leftover `priority`
Dataview pill in Live Preview is non-canonical: uppercase values,
`P2`, `urgent`, duplicates, mismatched brackets, fields on non-task
lines. CSS flags it with full opacity and a dashed orange border,
matching the freshness repair flag, scoped to
`body.bob-priority-marks .markdown-source-view.is-live-preview`.

**Tooltip.** The mark carries `role="img"`, an `aria-label`, and
`data-tooltip-position="top"`, lines joined with `\n`, never
containing `::`. Value names are capitalized (`High`). On the
ladder: `P2 · Medium priority`, then `Rolls 8–30 days ahead`, then
`Space to change` (equal bounds read `Rolls 5 days ahead`;
1–1 reads `Rolls 1 day ahead`). Off the ladder with the ladder
known: `Highest priority`, then `Not on the P1–P4 ladder` (first
and last ladder labels, or the single label for a one-level
ladder), then `Space to change`. Ladder unknown (missing,
unreadable, or invalid config, no matching entry, or mobile):
`Medium priority`, then `Space to change`.

**Surfaces and interaction.** Live Preview uses a `Prec.highest`
ViewPlugin emitting `Decoration.replace` with a widget; when the
character before the opening bracket is a space the range folds it
and the widget restores the gap, so the mark beats Dataview's pill
widget by position. The mark hides while any selection range
overlaps the field span, and a mousedown places the cursor at the
field start and focuses the editor — it never writes;
`Space` stays the one way to change priority. Widget
equality compares a model key, so unchanged marks never flicker;
rebuilds happen on doc, viewport, or selection changes, Live Preview
or file switches, and a refresh effect. No marks in source mode.
The rendered-view post-processor (sort order 50, before Dataview's
inline-field pass at 100) splits the text node into before / mark /
after, covering reading view, embeds, hover previews, Dataview
`TASK` views, and Tasks descriptions that still carry a
non-trailing field. Tasks query results are CSS-only (no tooltip,
accepted; the `li` already carries `data-task-priority`).

**Session toggle.** The command "Toggle task priority marks" (id
`toggle-priority-marks`) is session-only and on by default. It flips
`body.bob-priority-marks` (which also gates the Tasks CSS and the
repair flag), dispatches the refresh effect to every markdown
editor, triggers the Tasks re-render event, and shows the Notice
`Priority marks on` / `Priority marks off`. When off, JS creates no
marks.

**Programmatic reuse.** `api.priorityMarks` (namespace v1,
top-level api stays v3) exposes `model(value)` and
`render(host, value, options)`: synchronous, never throwing;
`render` appends to `host` and returns the element, or `null` for
non-Tasks values. `options.decorative` renders `aria-hidden` with no
label for surfaces that already show a P-label;
`options.inheritColor` makes the ink `currentColor`.

**Rejected alternatives.** Changing storage to Tasks emoji or
P-codes breaks the Tasks Dataview format and rewrites bob-cli
parsers and writers, capture, and the Task Card, plus about 430
vault lines. A CSS-only restyle of the Dataview pill (like
`dependsOn`) cannot read the value text, so it cannot pick a glyph
per level. Lucide `signal-*` icons inline are stroke-only with no
track, hard to read at 0.8em, and P4 becomes a lone dot. A
per-level hue ramp clashes with the status colors while the existing
ramps already disagree. A P-label beside the glyph doubles the width
on every line; the label is one hover away and on the Task Card.
Marks on P0 tasks would glyph nearly every line with nothing to
replace. Click never opens the Task Card: display surfaces never
act. JS mutation of Tasks' DOM or a MutationObserver is fragile
across re-renders and costly; CSS on Tasks' own
`data-task-priority` is exact.

**Conformance vectors** (default ladder: P1 `high` 2–7, P2 `medium`
8–30, P3 `low` 31–90, P4 `lowest` 91–365; ⏎ separates tooltip lines):

| #    | Input                                                      | Expected                                                                               |
| ---- | ---------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| PM1  | `- [ ] #task A [priority:: high] ^a`                       | 4 bars · `P1 · High priority⏎Rolls 2–7 days ahead⏎Space to change` · fold space |
| PM2  | `- [?] #task B [priority::medium] [scheduled::2026-10-22]` | 3 bars · `P2 · Medium priority⏎Rolls 8–30 days ahead⏎…` · not a digit row under blocked-reason marks with a 2026-11-01 today (the date is past), so the bars stay |
| PM3  | `- [ ] #task C (priority:: low)`                           | 2 bars · P3, 31–90                                                                     |
| PM4  | `- [ ] #task D [ priority:: lowest ]`                      | 1 bar · P4, 91–365                                                                     |
| PM5  | `- [ ] #task E [priority:: highest]`                       | urgent · `Highest priority⏎Not on the P1–P4 ladder⏎Space to change`             |
| PM6  | PM2 with the ladder unknown                                | 3 bars · `Medium priority⏎Space to change`                                      |
| PM7  | `- [ ] #task F [priority:: High]`                          | no mark (repair pill)                                                                  |
| PM8  | `- [ ] #task G [priority:: P2]`                            | no mark                                                                                |
| PM9  | `- [ ] #task H [priority:: high] [priority:: low]`         | no mark on either                                                                      |
| PM10 | `- [ ] #task I [priority:: high)`                          | no mark                                                                                |
| PM11 | `- plain bullet [priority:: high]`                         | no mark                                                                                |
| PM12 | ``- [ ] #task J `[priority:: high]` ``                     | untouched (code)                                                                       |
| PM13 | ladder `{P1, highest, 1–3}`, `[priority:: highest]`        | urgent · `P1 · Highest priority⏎Rolls 1–3 days ahead⏎…`                                |
| PM14 | ladder `{P1, high, 5–5}` / `{P1, high, 1–1}`               | `Rolls 5 days ahead` / `Rolls 1 day ahead`                                             |
| PM15 | `- [x] #task K [priority:: high]`                          | 4 bars, resting tone (CSS)                                                             |
| PM16 | `> - [ ] #task L [priority:: medium]`                      | 3 bars (quote-aware)                                                                   |
| PM17 | `- [ ] #task M x[priority:: low]`                          | 2 bars, no fold space                                                                  |
| PM18 | `- [?] #task N [priority:: medium] [scheduled:: 2026-11-20]` with block marks on | 3 bars · `P2 · Medium priority⏎Rolls 8–30 days ahead⏎…`                                |
| PM19 | the same row with block marks off                             | 3 bars · `P2 · Medium priority⏎Rolls 8–30 days ahead⏎…`                                |

**Live verification (Bryan, in Obsidian)** — still pending:

- P1–P4 and highest look right in light and dark themes
- the cursor or a click reveals the raw field
- `dash.md` Tasks results show glyphs, not emoji
- the Task Card shows the glyph beside P1–P4
- a hand-broken `[priority:: High]` shows the dashed repair pill
- the toggle restores the pills and emoji and then turns the marks back on
- closed tasks look resting
- fresh marks and priority marks sit together cleanly
- Metadata Menu does not double-decorate
- mobile (iOS) renders the glyphs

### Recommended roll and priority decay

`Ctrl+Enter` (`Cmd+Enter` on macOS) takes the recommended roll in one
keypress, and the date it will write is shown in the Task Card's
recommendation banner. `Space` followed by `Ctrl+Enter` applies the
cached recommendation from the card's first screen with no navigation; the
same chord also works inside the Schedule stage. The roll follows a configurable
decay ladder read from the task's Schedule Log. A level is re-rolled `rolls` times
(default 1), the next recommended roll moves the task one level down
(P2 → P3), and past the last level it cancels the task.

| Gesture | Behavior |
| --- | --- |
| `Ctrl+Enter` on the Task Card or in the Schedule stage | Takes the recommended roll and closes the picker |
| `↵` on the Schedule row | Opens the date stage as before; never decays or cancels |
| `↵` on the pinned `🎲 P2 roll` row | Explicit same-level roll; counts toward the streak |
| `Ctrl+Enter` with no recommendation | On the card, a notice and no write; in the Schedule stage, behaves exactly like `↵` |
| `Ctrl+R` on the Task Card | Re-rolls the recommendation's date when it has one; no write |

A recommendation exists only for an open task whose priority value is one of
the configured levels. There is none for implicit P0 (no priority field), an
unconfigured value, plain bullets, or closed tasks.

The ladder, with `level` the current level, `streak` its roll streak, and
`limit` its roll limit (`levels[].rolls`, else `decay.rolls`, else `1`):

| Condition | Recommendation | Writes |
| --- | --- | --- |
| decay disabled (`decay: false`) | roll at `level` | date in `level`'s window, `🎲 P2 roll …` |
| `streak < limit` | roll at `level` (step `streak + 1` of `limit`) | date in `level`'s window, `🎲 P2 roll …` |
| `streak >= limit` and a next level exists | decay to the next level | priority field → next level's value, date in the next window, `🎲 P2 → P3 decay …` |
| `streak >= limit` at the last level | cancel | `[-]`, `[cancelled:: today]`, Cancel Log `🍂 decayed past P4 after 1 roll` |
| cancel recommended on a recurring task | unavailable | nothing; the picker shows a notice and writes nothing |

A decay does not count as the first roll at the new level: with the default
`rolls: 1`, every level grants two windows — entering it, then one roll.
Lifecycle with the default config (P1–P4 with windows 2–7, 8–30, 31–90,
91–365):

| # | Gesture | Entry written | Next `Ctrl+Enter` recommends |
| --- | --- | --- | --- |
| 0 | Task Card `2` (P2) | `🎲 P0 → P2 · in **12** (8–30) days` | P2 roll (1/1) |
| 1 | `Ctrl+Enter` | `🎲 P2 roll · in **20** (8–30) days` | P2 → P3 |
| 2 | `Ctrl+Enter` | `🎲 P2 → P3 decay · in **45** (31–90) days` | P3 roll (1/1) |
| 3 | `Ctrl+Enter` | `🎲 P3 roll · in **60** (31–90) days` | P3 → P4 |
| 4 | `Ctrl+Enter` | `🎲 P3 → P4 decay · in **120** (91–365) days` | P4 roll (1/1) |
| 5 | `Ctrl+Enter` | `🎲 P4 roll · in **200** (91–365) days` | Cancel task |
| 6 | `Ctrl+Enter` | Cancel Log `*<today>* — 🍂 decayed past P4 after 1 roll` | — |

The streak is derived from the Schedule Log, never stored. Only the marker's
direct child bullets are read, newest first, and each entry's reason is
classified:

| Entry (head or reason) | Class | Effect on the streak |
| --- | --- | --- |
| `🎲 <L> roll` where `<L>` is the current level, with no `→` | roll | counts; keep walking |
| `🎲 <anything> randomize` (from `bob task reroll`) | randomize | transparent: skip it and keep walking |
| `🎲 <from> → <to> decay` | decay | stops |
| `🎲 <from> → <to>` or `🎲 <L>` (a priority-level pick) | other | stops |
| `🎲 <other label> roll` (the priority was hand-edited since) | other | stops |
| a typed reason, `🤷 no reason given`, or any unparseable bullet | other | stops |

In one sentence: only reasonless, same-level recommended rolls build a
streak; any deliberate scheduling decision resets it. Conformance vectors
(current level P2, limit 1 unless noted; entries newest first):

| # | Schedule Log entries (reason only) | Streak | Recommendation |
| --- | --- | --- | --- |
| 1 | (no log) | 0 | roll P2, step 1/1 |
| 2 | `🎲 P1 → P2 · in **9** (8–30) days` | 0 | roll P2 |
| 3 | `🎲 P2 roll · in **17** (8–30) days`, `🎲 P1 → P2 · …` | 1 | decay P2 → P3 |
| 4 | `🎲 P2 randomize · in **9** (8–30) days`, `🎲 P2 roll · …` | 1 | decay P2 → P3 |
| 5 | `waiting on the API review`, `🎲 P2 roll · …` | 0 | roll P2 |
| 6 | `🤷 no reason given`, `🎲 P2 roll · …` | 0 | roll P2 |
| 7 | `🎲 P2 · in **12** (8–30) days`, `🎲 P2 roll · …` | 0 | roll P2 |
| 8 | `🎲 P1 roll · …` | 0 | roll P2 |
| 9 | `🎲 P2 roll · random in 8–30 days` | 1 | decay P2 → P3 |
| 10 | current P4: `🎲 P4 roll · …` | 1 | cancel; a recurring task is unavailable instead |
| 11 | `decay.rolls: 3`: two `🎲 P2 roll` entries, then three | 2, then 3 | roll P2 step 3/3, then decay |
| 12 | `decay: false`: five `🎲 P2 roll` entries | 5 | roll P2, no step |
| 13 | P2 has `rolls: 0`, no log | 0 | decay P2 → P3 |
| 14 | current P3: `🎲 P2 → P3 decay · …` | 0 | roll P3 |
| 15 | P4 has `rolls: 0`, current P4, no log | 0 | cancel |

The `decay` block lives on the priority property in
`~/.config/bob/config.yml`:

```yaml
- name: priority
  values: priority
  schedules: scheduled
  # Ctrl+Enter on `scheduled` takes the recommended roll. Each level allows `rolls`
  # same-level rolls (read from the task's Schedule Log); the next recommended roll
  # decays the task one level (P2 → P3), and past the last level it cancels it.
  # `decay: false` makes Ctrl+Enter a plain same-level roll that never decays.
  decay:
    rolls: 1
  levels:
    - label: P1
      value: high
      min_days: 2
      max_days: 7
      # rolls: 3   # optional: this level's own roll limit
```

`decay` absent, `true`, or `{}` means enabled with one roll per level.
`decay: false` makes `Ctrl+Enter` a plain same-level roll that never decays.
`decay.rolls` must be a non-negative integer (`0` means every recommended roll
decays); `levels[].rolls` overrides it for one level. `decay` and `rolls` are
rejected on non-priority properties, as `levels` is.

In batch sessions (`N<Space>` and Task Link), every open target with a
configured priority gets its own recommendation from its own line and Schedule
Log, and the `scheduled` row previews the mix (for example
`4 tasks · 2 roll · 1 decay · 1 cancel`). Targets with no recommendation are
skipped and reported. One `Ctrl+Enter` applies the whole batch in a single
guarded write: one undo step in counted sessions, all-or-nothing preimages in
link sessions. If any cancel target is recurring, the whole batch is refused
and nothing is written.

To keep a task at its level, re-pick its priority level or reschedule it with
a typed reason — both reset the streak. `bob task reroll` entries never count
for or against it.

### Approved-decay decision planner

The shared approved-decay action planner (`planFreshnessDecayCard` in
`bob-navigation-hotkeys`, covered by
`scripts/test-navigation-decay-planner.cjs`) composes the recommendation,
refresh, and log-insertion planners above into one stable, previewed card
model for keep-streak decisions. It is pure: every displayed date is rolled
exactly once from an injected random source, the model is frozen, and approval
persists the preview without re-rolling. The planner never writes; the card
interaction and guarded commit landed with the decision-card phase
(`FreshnessDecayCardModal` in bob-navigation-hotkeys 1.69.0, covered by
`scripts/test-navigation-decision-card.cjs` plus the real-handler suite
`scripts/test-navigation-decision-card-handlers.cjs` in 1.70.0). The press
opens the card and writes nothing; every approval revalidates the task line,
local day, decay config, trigger eligibility, the child Schedule Log, and the
priority ladder config, then reuses the previewed plan/date through
the existing transactional writers (one undo step). Esc writes nothing and
retains the anchor; stale inputs rebuild for a fresh choice.

- **Step down (Enter).** The card follows one rung at a time: WIP moves to Next,
  Next moves to Ready, Ready enters the first configured level whose
  `min_days` meets the effective refresh interval (unless
  `freshness.decay.enter` names a valid fixed level), and each P-level moves to
  the next configured level. At the last level, Step rolls again at that level
  rather than cancelling. Priority changes show one previewed future date and
  write the rung change, Schedule Log entry, and dated Rotten Log entry in one
  undo step. Lane moves write no Schedule Log or Work Log entry. A missing
  ladder, invalid level, or date that cannot defer into the future disables
  that step with an explanation.
- **Less often (L).** The next refresh preset strictly above the current
  interval (7 → 14 → 30 → 90); at 90+ the existing custom refresh picker
  takes over constrained to a longer value ≤ 365, and at 365 the row is
  unavailable.
- **Stay (Alt+F).** Available on every rung, opens the reason stage for
  "Stay in/at <rung>?" with the logged-keeps history and exact entry preview.
  Enter stamps and clears the keep streak, then writes a dated
  `stayed in/at <rung> after N keeps` Rotten Log entry in the same undo step;
  blank reason text is logged as `🤷 no reason given`. Esc returns to the card,
  and a second Esc writes nothing. **Reword (E)** and **Less often** stamp and
  clear; **Drop (D)** cancels through the existing guarded cancel writer and
  adds a dated `dropped after N keeps` Rotten Log event in the same undo step.
  Every Step also logs its rung transition in Rotten Log.
- **Kept-count tails.** Schedule-changing decisions append a rung-qualified
  `· kept N× in/at <rung>` after
  the existing reason head (`🎲 P0 → P2 decay · in **17** (8–30) days ·
  kept 3×`), so the classification table above keeps its meaning.
- **Review-decision entries.** Less often and Reword write dated Schedule Log
  entries (`🎲 less often · every 7 → 14 days · kept 3× at P2`,
  `🎲 reword · kept 3× in Next`) with no fabricated scheduled date change;
  both classify as `other` and deliberately reset the roll streak. Step, Stay,
  and Drop write one dated Rotten Log entry. Drop also writes a dated Cancel
  Log entry (`🍂 dropped after 3 keeps`) and preserves keeps history on the
  closed line.
- **Explicit levels (1–4)** appear only on Ready and preview one roll per
  configured level in ladder order, each with reset; absent levels are never
  invented. WIP, Next, and P-level cards show only Step, Stay, Reword, and
  Drop. An invalid priority config disables priority-changing actions while
  preserving lane steps, Stay, Reword, Less often, and Drop.

### Schedule-log reason prompt

The log records every scheduled change the `Space` Task Card makes; the
prompt appears only when the reason is not already known. After choosing a
`scheduled` date from a typed date or a preset in the Schedule stage, one
review opens before anything is written: Reason focused, plus optional Work
summary when any explicitly targeted Next/Pending task qualifies. Pressing `↵`
with text in Reason logs it as a dated entry under a managed
`🗓️ **SCHEDULE LOG**` child bullet on the task. Pressing `↵` on an empty
Reason depends on whether the task already has that marker: on a task with no
log yet it still writes the date only, with no entry and no marker created; on
a task that already has a `🗓️ **SCHEDULE LOG**` it records
`🤷 no reason given` as a dated entry, so the history the task is already
keeping has no gaps. The marker is the opt-in — once a task has one, its log is
complete, and a task without one is never given one by a skipped review.
Pressing `Esc` or `Ctrl+[` in the review cancels the whole modal, including the
date itself, so nothing is written.

An inline reason (`3 waiting on API`) skips the Reason field; Shift+Enter skips
the reason by the blank-reason rule without skipping an applicable Work Log.
Empty fields plus Enter skip both optional logs, and a blank Work summary still
writes no Work Log.

```markdown
- [?] #task Ship the thing [priority:: medium] [scheduled:: 2026-08-20] ^ship
  - ⛓️ **DEPENDS ON:** [[#^blocked-by-this]]
  - Some freeform note I wrote by hand
  - 🗓️ **SCHEDULE LOG**
    - _2026-08-13 → 2026-08-20_ — waiting on the API review to land
    - _2026-08-06 → 2026-08-13_ — was out sick
```

Entries are nested one level under the marker bullet and read newest first: the
top entry always answers why the task is scheduled where it is now. The
italicized date span shows the previous value on the left and the date just
chosen on the right; a task's first entry has no previous value and reads
`*<date>* — <reason>`. The marker itself is appended as the last direct child
of the task the first time a reason is logged, after any hand-written notes or
dependency links; once it exists, it is reused in place and never moved or
duplicated.

Choosing a priority level, or the pinned priority-roll suggestion in the
`scheduled` stage, never prompts: the software chose the date, so it writes its
own deterministic reason immediately. These entries, and a skipped reason
prompt on a task that already keeps a log, are marked with a leading emoji so
they read as machine-written months later — 🎲 for a date the software rolled,
🤷 for a date the user chose but declined to explain:

| Gesture                                                       | Reason text                                                             |
| ------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Priority level picked, previous level differs                 | `🎲 <from> → <to> · in **<chosen>** (<min>–<max>) days` |
| Priority level picked, task had no priority field             | `🎲 P0 → <to> · in **<chosen>** (<min>–<max>) days` |
| Priority level re-picked unchanged                            | `🎲 <level> · in **<chosen>** (<min>–<max>) days` |
| Pinned roll suggestion chosen in the `scheduled` stage         | `🎲 <level> roll · in **<chosen>** (<min>–<max>) days` |
| `Ctrl+Enter` recommended decay on the `scheduled` row          | `🎲 <from> → <to> decay · in **<chosen>** (<min>–<max>) days` |
| Reason prompt skipped on a task that already has a log         | `🤷 no reason given` |
| `bob capture <text> %p<N>` rolls the scheduled date            | `🎲 P0 → <to> · in **<chosen>** (<min>–<max>) days` |
| `bob task reroll` re-rolls a due task                             | `🎲 <level> randomize · in **<chosen>** (<min>–<max>) days` |

`bob capture` has no interactive stage, so it never prompts for a reason and
never writes the `🤷 no reason given` fallback: a captured task is always a
brand-new line, so it can never already keep a log for that fallback to
append to.

`bob task reroll` rolls the same configured windows vault-wide for every due
prioritized task and records the `🎲 <level> randomize` reason above; see
[randomize.md](randomize.md).

The recommended same-level roll (`Ctrl+Enter` when the streak is under the
limit) writes the existing `🎲 <level> roll` reason, not a new one.

An automatic entry — a roll, or a skipped prompt on a task with a log — is
skipped when the resulting date equals the date the task already has, because
writing a change that did not happen would be noise. A typed reason is a
human decision and is written even when the chosen date equals the current
one. Pressing `Ctrl+D` to remove `scheduled` still writes nothing; removal is
not a reschedule. In a counted priority session (`N<Space>` →
`priority`), each task's entry uses its own previous priority level, since
counted tasks can start from different levels. The counted `scheduled` session
(pinned roll suggestion) still applies one shared reason, because the
suggestion is only pinned when every counted task shares one configured
priority. A counted session's skipped-prompt fallback is likewise applied per
task: only the counted tasks that already keep a log get an unexplained entry,
and a task without one is left untouched exactly as it would be outside a
counted session.

### Scheduling Work Log prompt

Scheduling a Pending (`[/]`) or Next (`[*]`) task offers one optional Work
Log summary before anything is written. The prompt appears after the
Schedule Log reason stage for an explicit `scheduled` date, and directly for
a priority pick, a pinned roll, or a recommended roll/decay. It applies to
every scheduling gesture — typed dates, presets, priority rolls, pinned
rolls, and recommended rolls/decays — whether the resulting date is future,
today, past, or unchanged. Ready, Blocked, closed, and non-task bullets keep
the existing flow with no prompt, as do cancel, lane, picker refresh,
`dependsOn`, and property-deletion rows. The Pending Alt+F / Ctrl+Alt+F
refresh prompt is separate from this scheduling Work Log prompt and is
documented in `docs/freshness.md`.

The stage is titled `Schedule task` (`Schedule N tasks` for a batch). It
shows a `Work summary` input with the placeholder
`What did you get done? (optional · ↵ to skip)`, a preview of the dated
entry, where it will be saved, the frozen scheduling result, and a
`nothing written yet` note. Pressing `↵` with text commits the schedule plus
one `*YYYY-MM-DD HH:MM* — <summary>` entry per qualifying task; pressing `↵` empty
commits the schedule with zero Work Log writes. A skipped prompt never
creates a marker and never writes a `🤷` fallback. Pressing `Esc` cancels the
entire gesture, including the chosen date, the Schedule Log reason, and any
Pomodoro cleanup, so nothing is written.

Only explicit targets qualify: the task under the cursor, the counted tasks,
or the linked tasks. A directly selected Pending/Next `^prj` task prompts
and logs on that lifecycle task; tasks that only receive a propagated project
schedule never get an entry. In a batch the prompt is asked once; the shared
summary goes only to the qualifying Pending/Next targets, and the preview
names the qualifying count. In a mixed recommendation batch only the eligible
roll/decay targets receive entries; cancel and skip targets never do.

```markdown
- [/] #task Ship the thing [scheduled:: 2026-10-05] ^ship
  - 🛠️ **WORK LOG**
    - *2026-10-02 14:32* — Finished the API review
```

The entry uses the same shape as lane-release Work Logs, newest first under
the task's direct `🛠️ **WORK LOG**` child. Whitespace is normalized with
Markdown preserved; `::` warns as an inline field. The notice adds a
`1 Work Log` chip when entries are written.

### Deferring a task prunes it from today's open Pomodoros

When one of these `Space` gestures leaves a task carrying a strictly
future `scheduled` date, Bob Navigation Hotkeys also removes every live link
to that task from today's daily note that sits under an **open** top-level
Pomodoro entry:

| Gesture                                                   | Pruned targets                                                                                              |
| ---------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `scheduled` → future date (typed, preset, or pinned roll) | the one task                                                                                                 |
| `priority` → P1–P4 (rolls a future date)                  | the one task                                                                                                 |
| `N<Space>` → either of the above                   | every counted target whose own resulting date is future                                                      |
| `^prj` project `scheduled` → future date                  | every ordinary task that got a future schedule from the project, **plus the `^prj` task itself**             |

An "open" Pomodoro entry is a top-level (`- [c] ...`) checkbox line in the
daily note's `## Pomodoros` section whose status is anything other than `x`,
`X`, or `-` — the same rule
[`bob task reconcile`](task-status-hooks.md) uses to decide which entries
seed its promotion graph (see `pomodoro::open_ledger_task` in `bob-cli`).
Leaving a deferred task's link under one of these entries would otherwise
keep promoting its whole dependency chain and keep it registering as recent
activity, even though it is no longer part of today's work.

A struck link (`~~[[Tasks#^x]]~~`) is a retired record of work already done
and is never touched, and entries that are already closed or cancelled
(`[x]`, `[X]`, `[-]`) are skipped entirely — nothing under them is ever
pruned. When the link is a bullet's entire body (aside from an optional
leading `🍅 ` marker), the whole bullet — and anything nested under it — is
removed; otherwise only the matched link token is removed and the bullet's
remaining text survives. Only **today's** daily note is touched; a link in a
previous day's ledger is left alone. Pruning is one-way: pressing `Ctrl+D` to
remove a task's `scheduled` value never restores a link that a prior deferral
removed, and re-adding one is the same manual `Ctrl+Shift+O`/`^^` gesture used
to link it the first time.

```markdown
## Pomodoros

- [ ] Current (0900-0930)
  - [[Tasks#^ship]]
  - [[Tasks#^stay]]
```

Deferring `^ship` to a future date leaves only the task that is still part of
today's work:

```markdown
## Pomodoros

- [ ] Current (0900-0930)
  - [[Tasks#^stay]]
```

The picker's notice reports what happened with a `removed N Pomodoro link`
chip; if the daily note changed underneath the picker between the snapshot
and the write, the schedule itself is still kept and the notice instead shows
a `not removed` chip — the write is never retried automatically.

### Cancelling a task

The `Space` Task Card (`bob-navigation-hotkeys:set-bullet-property`)
offers **Cancel** as `x`. It appears only when at least one target is an open
`#task` (`" "`, `*`, `/`, or `?`); it is hidden on closed tasks, plain
bullets, and anywhere the cursor is not on a task or Task Link. The key opens
a reason stage — nothing is written yet. Type an optional reason and press
`↵` to cancel; `Esc` or `Ctrl+[` at either stage writes nothing. On a single
open recurring task, `x` opens **Skip or stop** instead: Skip this occurrence
is the default (Enter) and Stop repeating is an explicit choice; both take an
optional reason and go through Bob Ledger Tools `commitClose`. A counted or
Task Link batch that includes a recurring row stays disabled and names that
same Task Card gesture. The decay
card accepts `x` as an alias for existing `d` Drop.

The row supports the picker's three target modes: the `#task` line under the
cursor, a counted session (`N<Space>` cancels the current task plus
the next N tasks, skipping already-closed targets), and a Task Link session
(cancels the linked open tasks in their own notes). `^prj` lifecycle tasks
are allowed; `bob projects sync` already maps `[-]` to `status: canceled`.

Each cancelled task is rewritten as `[-]` with `[cancelled:: YYYY-MM-DD]`
upserted before any trailing `^block-id` (replacing an existing `cancelled`
field), matching what Obsidian Tasks itself writes so Tasks queries, `done`
filters, and `### Done & Canceled` grouping treat it the same. A cancel
dated today also gets its `[closed_at::]` minute
([Task instants](task-instants.md#witness-rule)). Nothing else on the line
changes: `scheduled`, `dependsOn`, `id`, `priority`, `created`, and `#hide`
are untouched (a cancelled task drops out of every lane view by
itself since Cancelled counts as done).

A [cancel-label commit](task-relations.md#17-cancel-labels) on a `^prj`
cancels that lifecycle task the same way Task Card `x` does: `[-]` and
`[cancelled:: today]` with the draft's `[closed_at::]` minute, then
`bob projects sync` maps it to frontmatter `status: canceled` and cascades
to its open work in the locked lifecycle settle; see
[Cancelling a project](#cancelling-a-project). This is a `!` break: open
residents no longer stay open on cancel. Outside dependents still recover
through the ordinary recovery path with no successor offers.

A [complete-label commit](task-relations.md#18-complete-labels) on a
`^prj` closes that lifecycle task the same way `!` or Ctrl+Enter does:
`[x]` and `[completion:: today]` with the draft's `[closed_at::]` minute.
Open residents stay open; recovery unblocks residents that were blocked only
by the project, and the close offers successors like any other managed Done.

```markdown
- [-] #task Add new `Agents` sub-tab to `Artifacts` tab! [closed_at:: 2026-09-30T14:32]
  [priority:: high] [created:: 2026-08-14] [cancelled:: 2026-09-30] ^agents-tab
  - ❌ **CANCEL LOG**
    - _2026-09-30 14:32_ — Superseded by [[sase_art_links_panel#^agents-sub-tab]]
```

The reason is recorded in a managed `❌ **CANCEL LOG**` child (the `❌` is
U+274C, written without a variation selector). Its entries use the same
`*YYYY-MM-DD HH:MM* — <reason>` shape as the Work Log, newest first;
`[cancelled::]` stays a calendar date. A new log is inserted as the task's
**first** direct child — the verdict reads first — while a task that already
keeps one (cancelled, reopened, cancelled again) gets the new entry prepended
under the existing marker, wherever it sits. A marker nested under a
grandchild does not count. An empty reason writes no log, unless the task
already keeps one: then it gets `*YYYY-MM-DD HH:MM* — 🤷 no reason given`,
the same "a kept history has no gaps" rule the Schedule Log uses.

`bob gcal sync` is an opt-in writer: when a synced event is declined,
deleted, or moved in Google Calendar, it cancels the untouched Event Task
with `Declined in Google Calendar`, `Deleted in Google Calendar`, or
`Moved to Fri 2026-10-31 in Google Calendar`, creating the log when the
task has none.

Past the last decay level, `Ctrl+Enter` on the `scheduled` row cancels with
the reason `🍂 decayed past <level> after <n> roll(s)` — just
`🍂 decayed past <level>` when the streak is 0; see
[Recommended roll and priority decay](#recommended-roll-and-priority-decay).

Side effects apply immediately, for feedback. Every live link to a cancelled
task with a block ID is removed from today's open Pomodoros with the same
dedicated-bullet/token semantics as direct Task Card cancellation: a dedicated
link bullet with no authored child content goes with its subtree. When a child
list item or nonblank continuation text survives, the link becomes the task's
clean display text and the child content stays; other bullets lose only the
link token.
Struck links, closed Pomodoros, and other days' notes stay.
[`bob task reconcile`](task-status-hooks.md#canceled-task-references) does
not re-derive that same cleanup: its canceled-reference pass also removes
struck links, which this immediate prune keeps, and it keeps child notes under
a dedicated link bullet by replacing the link with the task's clean display
text.
Reconcile stays authoritative for later healing. After the writes land, the
picker reuses the Task Status Cycler
`api.recoverBlockedDependents` recovery: a Blocked dependent with no
remaining open dependency and no future `scheduled` date becomes Ready. The
notice card summarizes the result with `removed N Pomodoro links`,
`unblocked N dependents`, and plan-budget chips as applicable.

Refusals write nothing: recurring tasks in a counted or Task Link batch (a `[repeat:: …]`, `(repeat:: …)`, or
`🔁` line — skip or stop a single recurring task from the Task Card with `Space x`), stale preimages (the note changed under the picker), and a failed
Pomodoro prune (reported as a `Pomodoro links not removed` warning chip,
never rolled back). A single cancel is one editor undo step.

### Cancelling a project

Canceling a project's `^prj` cancels every open task in its note and its open
sub-projects in the same gesture, and each task says why. Reopening the
project brings that work back exactly as it was, with no Bob log left behind,
unless you have since given a task your own reason. This is a `!` break from
the old "open residents stay open" cancel contract; Done never cascades.

Members: when project **P**'s `^prj` becomes canceled, its members are every
open `#task` (`[ ]`, `[*]`, `[/]`, `[?]`) resident in P's note or its
[idea note](idea-notes.md#when-the-project-ends) at any nesting depth, other than the `^prj` line itself, plus the open `^prj` of each direct
child project whose scalar `parent:` resolves to P under the existing tree
rule. A child's own residents cancel through that child's own edge in the same
pass, top-down to a fixed point bounded at depth 16. Hidden rows, rows with
their own `dependsOn` or a future `scheduled`, and recurring rows are still
members; recurring rows cancel in place with no next occurrence. Never members:
closed rows, requirement checkboxes, note bullets and drawers, transcluded
targets (only the wrapper), Event Tasks, `[root::]` attribution, tasks in other
notes, and child projects already Done or Canceled with their subtrees.

Cascade entries are ordinary Cancel Log rows:

```markdown
- [-] #task Draft the launch post [closed_at:: 2026-12-06T07:30] [cancelled:: 2026-12-06] ^launch
  - ❌ **CANCEL LOG**
    - _2026-12-06 07:30_ — 📁 project canceled ·
      [[sase_blog_drafts#^prj|sase_blog_drafts]] · was Next
```

The grammar is `- *YYYY-MM-DD HH:MM* — 📁 project canceled ·
[[NOTE#^prj|NOTE]]` for residents and `📁 parent project canceled ·
[[PARENT#^prj|PARENT]]` for a child's `^prj`, with a lane tail ` · was Next`
or ` · was In Progress` only for `[*]` and `[/]`. The link uses the shortest
unambiguous target: the basename when unique, otherwise the vault-relative path
without `.md`. One gesture or one sync run shares one stamp; the stamp's own
date is the `[cancelled::]` date, and its minute is the `[closed_at::]`
companion on the `^prj` a gesture cancels and on every row it takes (a
recurring row stays date-only). A run that cascades a `^prj` cancelled
elsewhere (in Obsidian, or by a cancel label) stamps the rows it takes with
its own minute, the moment they cancel. The write also strips
`#prj_is_blocked`, prunes today's open Pomodoro links the same way a single cancel does (a
dedicated link bullet goes with any notes beneath it; the Pomodoro entry and its
recorded time stay; nothing is rebuilt on restore), and recovers outside
dependents through the ordinary recovery planner. Project residents are handled
by the cascade instead of individual dependent recovery.

A cascade entry is pristine when it is the newest Cancel Log entry, matches
the grammar with a strict minute stamp, resolves through the `NoteIndex` to
the expected note (for a task in an idea note, its owner), sits on the right row kind, and carries a matching
`[cancelled::]` date on `[-]` rows. Edited, reworded, hand-moved, or buried
entries are not pristine: your words win.

The restore invariant runs on every sync over every live note, never `done/`:

| Row | Named project's `^prj` | Action |
| --- | --- | --- |
| `[-]` | open | restore |
| `[-]` | `[-]` or `[x]` | leave it |
| open (rescued, Gmail, Alt+]) | any | clear the residue |
| `[x]` | any | leave it |

Restore removes the entry (and an emptied header), removes `[cancelled::]`
with its `[closed_at::]` minute, returns the lane from the tail (`*`, `/`,
else `[ ]`), and re-derives Blocked with reconcile's own predicates; it never
writes `[unblocked::]`. A reopened
project counts as live for that derivation even though its `status:` flips back
to `wip` later in the same pass, so its residents and sub-projects regain
`[?]` and `#prj_is_blocked` from its prerequisites or schedule at once. Clearing
removes the pristine entry and a stale `[cancelled::]` (with its minute) that
matches the stamp date. Trees restore top-down in one pass; restore is exact
per task block and idempotent.

Edge and fire-once: frontmatter `status` is Bob's memory of the last lifecycle
state, so a `[-]` `^prj` with non-`canceled` status is the pending edge and the
cascade fires once on that edge. A hand-rescued child stays open; a
hand-reopened `^prj` restores on the next run. Archive keeps a canceled
project's whole note in place, so restore never reaches into `done/`.

Refusals never truncate: a malformed or duplicate `^prj` in any member note, an
active descendant without `^prj`, a parent cycle, depth over 16, an ambiguous
basename parent joining the closure, or a recurring `^prj` on P refuses the
tree with `project_cancel_refused`, writes nothing, keeps the pending status
so the cascade retries after the fix, and exits 1.

Who writes what: `bob projects sync` cascades on the pending edge and restores
every run; `bob projects cancel|reopen` edits the `^prj` line then runs the
same pipeline as one transaction; Task Card `x` and cycler `Alt+[` delegate to
`bob projects cancel` on desktop (mobile and missing-binary fall back to
"its open tasks follow on the next projects sync"); other `^prj` writers settle
with `bob projects sync -o`; hand edits and Tasks checkboxes finish on the
next sync.

### Inbox routing

On an open inbox task, `Space`, `Alt+P`, `Alt+N`, and the `Ctrl+Shift+Enter`
unlink ask where the task goes as the last step before they write. `Alt+P`
applies the Task Card recommendation in one key, so it routes like any other
Task Card commit. A
`Ctrl+Shift+Enter` link asks first, so its Pomodoro picker suggests the
destination's type. An inbox note is `inbox.md` itself or an area note whose
frontmatter `parent` resolves to `inbox.md` (today `mac_inbox.md` and
`gkeep_inbox.md`); only direct children count, so a project filed under an
inbox is not an inbox note.

**Gesture order.** The Task Card opens exactly as today, with one extra
muted `Inbox` header chip (`Answers ask where this task goes first`) while
routing is armed. Pick an action and fill in its stages as today; at the
moment the card would write, the route picker appears instead. For a
`Ctrl+Shift+Enter` link, the route picker comes first, then the Pomodoro
picker suggesting the destination's type (with the `→ <dest>` chip), then the
block-ID prompt, which refuses an ID that already exists in the destination,
then the write and the move. `Esc` in either picker cancels the whole
`Ctrl+Shift+Enter` toggle with nothing written or moved — not even a new block
ID. `⇧↵` in the route picker keeps the task in the inbox, and the inbox-based
suggestion still applies. The unlink keeps its Work summary prompt first (for
In Progress), then the route picker right before the write. `Esc` in the
route picker returns to the exact Task Card surface it came from (card or
stage, typed input intact) with nothing written, or cancels the whole
`Ctrl+Shift+Enter` toggle with nothing written — not even a new block ID.
For `Alt+N`, the status probe's refusals come first and never prompt, a
Pending release keeps its optional Work Log prompt first, then the route
picker appears right before the lane write with `commit to Next` or
`release to Ready` (`N tasks · then …` for counted runs). `Esc` in the
route picker cancels the whole `Alt+N` gesture with nothing written.

**Route picker.** Header icon `inbox`, title `Route out of <inbox
basename>`, subtitle `<task text> · then <action>` (`<N> tasks · then
<action>` for counted sessions), placeholder `Where does this go? Filter
areas and open projects`. Destinations are the areas and open projects that
`Ctrl+Shift+M` can move a task to, minus every inbox note: the picker never offers another
inbox. Keys: `↑↓` select, `↵` moves and applies, `⇧↵` applies in place and
keeps the task in the inbox (today's behavior, for when the right home
does not exist yet), `Esc` / `Ctrl+[` goes back (Task Card) or cancels
(`Ctrl+Shift+Enter`). On `↵` the picker preflights the move against the
live source and destination (destination still an area or open project, a
`## Tasks` section where a project needs one, no block-ID collision); a
refusal shows a Notice and keeps the picker open, with nothing written.

**Act then move.** The action's existing writer runs unchanged, in place, in
the inbox note; then nav re-finds each routed task by identity (its block
ID, else its unique task text) wherever the write left it — a schedule or
lane change can regroup it under `### Blocked` or `### Next & In Progress`
— and moves them with the existing move engine (children carried, block
links rewritten vault-wide, freshness stamped like `Ctrl+Shift+M`). If the
action is refused, fails, or writes nothing, nothing moves. If the action
committed but the move fails, the action stays, the task stays in the
inbox, and the notice ends with `· still in <inbox>` (recoverable with
`Ctrl+Shift+M`). An ID-less task whose text matches another open inbox task
stays in the inbox with the `· still in <inbox>` notice: the move never
guesses. Unlike `Ctrl+Shift+M`, a routed move never focuses the
destination or parks the walk: the cursor stays in the inbox note on the
next inbox line.

For batch or headless moves, `bob task move SOURCE DEST` selects open tasks by
block id or literal line text. It preserves task status and freshness fields,
repairs vault links and dependency identities, and reports when `bob task
reconcile` should run for project-blocking changes. See
[`task-move.md`](task-move.md).

**Notices.** Task Card off the walk: the action's rich notice card, then
`Moved to <dest>` (`Moved <N> tasks to <dest>` counted). On a landing: the
rich card, then the walk toast with `Moved to <dest>` first. `Ctrl+Shift+Enter`:
one toast, the existing link/unlink text with `· moved to <dest>` appended
(preamble of the walk toast on a landing). `Alt+N`: one toast, the lane text
(`→ Next · 1 task`) and then `Moved to <dest>` on the next line (preamble of
the walk toast on a walk origin, settled as `route`).

**What does not route.** Closing gestures (the Task Card Cancel row `x`,
a cancelling `Ctrl+Enter` recommendation, decision-card Drop — a closed
task leaves the inbox through `bob task archive`); closed tasks, non-task
bullets, non-inbox notes; Task Link sessions (including `Alt+N` on a Task
Link line); the Alt+F decision card and
its Less often stage; `Ctrl+Shift+M`, `^^` linking, and the
Mac Capture task-toggle mirror. A capture that changes an existing inbox
task's status routes through `--inbox-route` and Bob Mac Capture's route
card (see [capture.md](capture.md#routing-inbox-tasks-out)). A routed answer
on a landing advances the walk exactly like any other answer (`route`
outcome); if the move did not commit, the walk settles exactly as today for
that action.

## Warnings

Warnings do not make the command fail and are not auto-fixed:

- An active project has no `^prj` task.
- The `^prj` description is still
  `<short_project_completion_criteria_goes_here>`.
- An ordinary task has multiple inline `scheduled` fields. That line is left
  unchanged until it contains exactly one.

Terminal projects are allowed to be missing `^prj`. `bob task archive`
skips a finished project entirely, so remaining closed tasks stay on that
note.

## Examples

Preview changes:

```bash
bob projects sync --dry-run
```

Use a temporary vault fixture:

```bash
bob projects list --bob-dir /tmp/bob-vault
bob projects sync --dry-run --bob-dir /tmp/bob-vault
```

Typical action output (the exact rows depend on the vault):

```text
  ok sase_blog  would set status: wip -> done  ^prj task checked
  ok bob        would remove #hide from ^prj  no non-hidden open tasks or open sub-projects
  ok athena     would add #hide to ^prj  project has open sub-projects
  ok abby_connect_four  would add blank line above ^prj  property card spacing
  ok roadmap    would hoist scheduled 2026-07-16 onto ^prj  leftover frontmatter
  ok roadmap    would schedule 4 tasks 2026-07-16  ^prj scheduled is future
  ok roadmap    would write projects catalog
  ok old_roadmap  would retire Sub-projects line
  hint: run `bob task reconcile` to reconcile derived [?] Blocked markers
```

Schedule propagation is reported once per project rather than once per task.
The summary totals task lines whose inline schedule was added or updated;
legacy `#hide` removals are reported separately.
