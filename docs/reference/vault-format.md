---
title: Vault format
description: Task-line anatomy, lanes, fields, and the note types that make up a Bob vault.
---

# Vault format

A Bob vault is an Obsidian Markdown folder. Paths are relative to the vault
root. `--bob-dir` overrides `BOB_DIR`, which defaults to `~/bob`.
See the [demo vault](../start/first-bob-day.md) for a working example.

## Task-line anatomy

Rendered line (canonical Markdown has no callout markers):

```bob-task
- [?] #task Review the intake queue [fresh:: 2026-10-13] [refresh:: 7] [keeps:: 2] [unblocked:: 2026-10-12] [scheduled:: 2026-10-20] [created:: 2026-10-01] [id:: work__queue] [dependsOn:: work__prep] ^queue
```

| # | Token | Meaning |
| --- | --- | --- |
| 1 | `- [?]` | List marker and Blocked checkbox. The symbol is the lane; Blocked is derived. |
| 2 | `#task` | Tracked-task identity. Exact `#task` is required. Display may show a teal hash glyph. |
| 3 | `Review the intake queue` | Description. Wikilinks and other tags may follow. |
| 4 | `[fresh:: 2026-10-13]` | Last human confirmation date. Absence means never confirmed (NEW). |
| 5 | `[refresh:: 7]` | Per-task review interval in days. |
| 6 | `[keeps:: 2]` | Keep streak on the current rung (WIP, Next, Ready, or P-level). Absence means 0. |
| 7 | `[unblocked:: 2026-10-12]` | Date of an automatic Blocked → Ready recovery. |
| 8 | `[scheduled:: 2026-10-20]` | Tasks scheduled date. Future dates keep the task Blocked. |
| 9 | `[created:: 2026-10-01]` | Capture date; not a freshness stamp. |
| 10 | `[id:: work__queue]` | Tasks id, derived from the note path and block ID when Bob mints it. |
| 11 | `[dependsOn:: work__prep]` | Derived projection of the Depends-On line. |
| 12 | `^queue` | Trailing block ID. Task Links and capture tokens point here. |

When present, `type` and `root` precede the freshness fields, followed by
`closed_at` and `created_at`. On the example line above,
[`@route+queue %o:hide`](capture-syntax.md#plus-tag-existing) inserts `#hide`
between `unblocked` and `scheduled`. The block ID stays last.

Captured blocked dependent:

```bob-task
- [?] #task Review the intake queue [created_at:: 2026-10-20T12:00] [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
```

Contract: [Task type suggestions](../task-types.md#pt13-task-type-suggestions),
[Task freshness fields](../freshness.md#2-fields-overrides-and-config),
[Task date marks](../date-marks.md),
[Task tag marks](../task-tag-marks.md),
[Task link marks](../task-link-marks.md),
[Today marks](../today-marks.md),
[Blocked-reason marks](../blocked-marks.md).

## Checkboxes and lanes

| Checkbox | Glyph | Lane name | Tasks type | Who writes it |
| --- | --- | --- | --- | --- |
| `[ ]` | ○ | Ready | `TODO` | Default for a new unscheduled task. Alt+N on Next or In Progress returns here. |
| `[*]` | ● | Next | `ON_HOLD` | Linking a Ready task under today's open Pomodoros, or Alt+N commit. Sticky. |
| `[/]` | ◑ | In Progress (WIP) | `IN_PROGRESS` | An in-progress Pomodoro close outcome, or Obsidian Alt+[ / Alt+]. Sticky. |
| `[?]` | ? | Blocked | `ON_HOLD` | Derived: open Depends-On targets, a future `scheduled` date, or a blocked project. |
| `[x]` / `[X]` | ✓ | Done | `DONE` | Completion (`!note:id`, `x!`, Obsidian Done). |
| `[-]` | ⊘ | Cancelled | `CANCELLED` | Cancel gesture. |

Next and In Progress keep their status when their Task Links disappear.
Only an explicit release (Alt+N, or the Task Card lane row) lowers them.
Blocked overrides every lane while its reason holds, then recovery returns
the task to its derived rank.

Configure Obsidian Tasks to the **Dataview** format and the `#task` global
filter, with a custom Blocked status whose symbol is `?`. Without
`.obsidian/plugins/obsidian-tasks-plugin/data.json`, native Tasks queries
use emoji format and several writers refuse Blocked transitions.

Contract: [Getting started](../getting-started.md#vault-requirements),
[Task drawers](../task-drawers.md),
[Task Status Hooks](../task-status-hooks.md),
[Next and Pending are sticky](../develop/decisions.md#task-lanes-are-sticky).

Checkboxes without `#task` directly under a task or requirement are
[requirements](../task-requirements.md). Later additions can carry their own
[`created_at`](../task-instants.md#write-gate) before any `^anchor`.
Only [notes](../task-anatomy.md) wear the default dot.

## Authored and derived fields

Edit the human-owned inputs. Reconciliation and capture project the rest.

| Field | Form | Ownership |
| --- | --- | --- |
| `scheduled` | `[scheduled:: YYYY-MM-DD]` | `%s<N>`, `%p<N>`, Task Card, or `bob task reroll`. Future dates block. Each outgoing Gmail turn with `#awaiting_reply` resets the date to local send date plus `gmail.sync.reply_wait_days`. Replies and bounces remove both. |
| `due`, `start` | `[due:: YYYY-MM-DD]`, `[start:: YYYY-MM-DD]` | Tasks dates used in recurrence calculations. Neither renders as a date mark. |
| `created` | `[created::YYYY-MM-DD]` | Written on capture (local date from `BOB_NOW`, `DATE`, or the clock). |
| `completion` | `[completion:: YYYY-MM-DD]` | Written when the task is Done. |
| `cancelled` | `[cancelled:: YYYY-MM-DD]` | Written when the task is Cancelled. |
| `created_at` | `[created_at:: YYYY-MM-DDTHH:MM]` | Optional birth [minute](../task-instants.md) beside `created`. |
| `closed_at` | `[closed_at:: YYYY-MM-DDTHH:MM]` | Optional close [minute](../task-instants.md) beside `completion` or `cancelled`. |
| `priority` | `[priority:: high]` (and the configured values) | Authored by `%p<N>` / Task Card. A missing field is implicit P0. |
| `id` | `[id:: note__blockid]` | Derived. Minted when a dependency writer needs one. Do not treat a hand edit as the identity source. |
| `dependsOn` | `[dependsOn:: a, b]` | Derived from the Depends-On line. |
| `fresh` | `[fresh:: YYYY-MM-DD]` | Human confirmation; `%f`/`%f0` stamps eligible captures at birth. Ordinary creation leaves it absent. |
| `refresh` | `[refresh:: N]` | Optional per-task interval, 1–365 days. |
| `keeps` | `[keeps:: N]` | Human keep streak on the current rung, 1–999. Reconcile lane raises clear it; automation never increments it. |
| `unblocked` | `[unblocked:: YYYY-MM-DD]` | Machine WRITE on automatic Blocked → Ready recovery, unless a skip applies. |
| `repeat` | `[repeat:: every day when done]` | [Rules](../recurring-tasks.md#rules-bob-understands) start with `every`. The first available date in order `due`, `scheduled`, `start` anchors the series. `when done` counts from the close date. Freshness flags PRE/POST checklists missing `when done`. See [recurrence marks](../date-marks.md#recurrence-not-a-date). |
| `type` | `[type:: NAME]` or `(type:: NAME)` | Overrides inheritance. Bob also reads `theme` in either form. Duplicate or invalid fields restore inheritance and show `repair`. Closed tasks retain the field. |
| `root` | `[root:: NOTE]` or `(root:: NOTE)` | Attributes work as if the task lived in NOTE, even after closure. Stats ignores and flags duplicate or invalid fields and missing, ambiguous or unfiled targets. A subproject still counts under its root and triggers a warning. |

Gmail's reply hold requires the exact tag `#awaiting_reply`. Bob inserts it
after `#prj_is_blocked` if present or after `#task` otherwise. During the hold,
Gmail uses the sole `[scheduled::]` field for the nudge date. Reconcile
leaves manual edits to both intact. See [Watch](../gmail.md#watch) and
[Awaiting A Gmail Reply Is A Tagged Schedule Hold](../develop/decisions.md#gmail-reply-wait-is-a-tagged-hold).

Session duration (`[t:: 15m]`) belongs on the Pomodoro row.

Contract: [Date marks fields](../date-marks.md#fields-and-glyphs),
[Freshness fields](../freshness.md#2-fields-overrides-and-config),
[Dependency field placement](../task-dependencies.md#3-identity-and-link-form).

## Depends-On line

A task's prerequisites live on one managed first-child line. That line is
the source of truth.

```markdown
- [?] #task Review the intake queue [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
	- ⛓️ **DEPENDS ON:** [[#^prep]]
```

The prerequisite's generated mirror:

```markdown
- [ ] #task Prep the intake [created::2026-10-20] [id:: work__prep] ^prep
	- 🧱 **BLOCKS:** [[#^queue]]
```

Writer form: `⛓️` (U+26D3 U+FE0F), space, `**DEPENDS ON:**`, space, then
plain Task Links joined by ` • `. No aliases, embeds, or strikes. An empty
list deletes the line and the field.

By default, Bob mirrors the source's `LINKS` on the target as `LINKED FROM`.

```markdown
- [ ] #task Fix flaky capture retries ^fix-retries
	- 🪢 **LINKS:** follow-up of [[#^retry-design]]
- [ ] #task Design a retry policy ^retry-design
	- 🪢 **LINKED FROM:** [[#^fix-retries]] (follow-up of)
```

Bob writes `🪢` (U+1FAA2 without VS16), a space, `**LINKS:**` or
`**LINKED FROM:**`, another space and entries joined by ` • `. Optional
labels precede outgoing links and follow incoming links in parentheses.
Empty lists remove the line. Relations neither block tasks nor count as
Pomodoro Task Links. [Labels](configuration.md#relations) can cancel,
complete or merge the source, or delay its agent.

Other managed children include `❌ **CANCEL LOG**`,
`🅰️ **ANSWER:**` ([one answer per question](../questions.md)),
`🧱 **BLOCKS:**`, frozen `🧱 **MOVED:**`, legacy `🧩 **Sub-projects:**` on `^prj` (retired),
`🗓️ **SCHEDULE LOG**`,
`🛠️ **WORK LOG**`, `🥀 **ROTTEN LOG**`, `📬 **REOPEN LOG**`,
`🤖 **AGENT LOG**` ([finished agent runs](../task-anatomy.md#agent-log)).

A task can own one [`sase` fence](../capture.md#sase-recipes).
An opener such as `sase @apollo` selects a configured machine.
The task's `#agent` tag requests a run.
[Unfinished TODOs](../task-todos.md) can require confirmation.

Contract: [Task dependency links](../task-dependencies.md).

### Task log entries

A stamp is the local, zero-padded 24-hour write minute `YYYY-MM-DD HH:MM`
(seconds truncate). Writers emit `*STAMP* — BODY`; readers also accept legacy
`*YYYY-MM-DD* — BODY` and reject other timestamp forms. Schedule keeps its
transition dates inside the italic lead: `*STAMP · FROM → TO*`,
`*STAMP · TO*`, or `*STAMP*`; legacy `*FROM → TO*` and `*TO*` stay valid.
Field dates such as `[cancelled::]` stay dates.

Capture prefixes plain [task notes](../capture.md#task-note-stamps) with
`*STAMP* — ` unless filed in the task's creation draft or recorded birth minute.

Rotten bodies keep their rung grammar: a counted keep is
`*STAMP* — <reason> · kept N× in <Rung>` (or `at <Level>` for P-levels);
blanks log `🤷 no reason given`. Stay, step, P4 re-roll, and drop use
`stayed in <Rung> after N keeps`, `🍂 <From> → <To> · after N keeps`,
`🍂 rolled again at <Level> · after N keeps`, and
`🍂 <Rung> → dropped · after N keeps`. Legacy `kept N×` means Ready;
`kept in Next` means an uncounted Next keep. Marker readers accept
emoji VS16, emoji-less `**ROTTEN LOG**`, legacy `**Rotten log**`, and an
optional colon. None is a Pomodoro Task Link; `<Level>` is the configured
label, not `[priority::]`.

The stamp is the commit minute, never a prompt-open, session-start, or note
date. One clock read covers every target and log kind, and
previews render the commit bytes. Pull-forward Schedule entries
keep `_` emphasis. Reopen's card alias keeps the arrival minute; dedup stays
keyed on the card id. bob-cli uses its resolved `now`; plugins use host
time. Logs never backfill; moves, splits, merges, promotions, and reversals
carry bytes unchanged. Displays append ` HH:MM`; Obsidian shows
[shorthands](../date-marks.md#stamps). Newest-first order resolves repeated
DST minutes.

## Lane, freshness, and Today

| Reading | What it is | Stored as |
| --- | --- | --- |
| Status | Ready / Next / In Progress / Blocked / Done / Cancelled | Checkbox symbol (see above). |
| Freshness | Whether a human has confirmed the task as written, and whether that confirmation is still due | `[fresh::]`, `[refresh::]`, `[keeps::]`, `[unblocked::]`. Never a lane change. |
| Today | Open tasks with a dedicated Task Link under today's **open** Pomodoros | Computed at read time. The 🍅 mark is display-only. |

The morning walk visits PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING →
NEXT → RECURRING → TICKLER → ROTTEN → POST. Tiers are a review queue, not extra checkboxes.

Today counts direct child bullets under open Pomodoros. After removing 🍅
markers, the bullet must contain only `[[target#^id]]` or `![[target#^id]]`.
Deeper bullets, mixed prose, Depends-On and Work Log lines never count.

Contract: [Today](../plan.md#today),
[Lanes](../plan.md#lanes-next-and-pending),
[Task freshness](../freshness.md),
[Review walk](../develop/decisions.md#review-walk-is-tiered).

## Review and Pending {#pending}

`bob plan` counts visible In Progress (`[/]`) tasks across the vault.
`bob ready NOTE` counts them in one note. Both exclude dependency-blocked
tasks, `#hide`, future schedules, `_templates` and `_conflicts`.

- [Review](../plan.md#the-review-lane) counts tasks whose own line links an agent that
  needs input, failed or returned work (default cap 8).
- Pending (WIP) counts the rest (default cap 10).

Dashboard sections also exclude `dash.md` and tasks linked or snoozed for today.
Both groups keep `[/]`. Caps only warn. The [morning walk](../freshness.md#4-evaluation)
includes only due tasks (`freshness.pending_interval`, daily by default).
A newer email reply takes precedence over REVIEW.

Release (Alt+N) returns In Progress to Ready and offers an optional Work Log
summary.

## Next {#next}

Next is the whole `[*]` lane under the same visibility rules as Pending.
The cap is 15 by default (`plan.max_next`). Linking a Ready task under
today's open Pomodoros raises it to Next; Alt+N does so without linking.

A Blocked task keeps no Task Link under today's open Pomodoros. Capture's
existing-task link on a task Blocked only by its own prerequisites drops
those links, then performs the gesture. Project-blocked residents stay
Blocked.

Contract: [Lanes (NEXT and PENDING)](../plan.md#lanes-next-and-pending),
[Capture link drop](../develop/decisions.md#capture-link-drops-blocking-deps).

## Note types

The checkbox line determines a task's home. Links and embeds never move it.

### Tasks sections

In areas and projects, Ready tasks sit directly under `Tasks` or a topic.
[`plan.split_lane_sections`](../task-status-hooks.md#one-section-or-three)
selects `Next & In Progress` or separate `Review`, `In Progress` and `Next`
headings. Empty groups disappear. When a linked agent note is unreadable,
an existing Review row can stay there even while Plan counts it as Pending.
[`bob task reconcile`](../task-status-hooks.md#status-grouping) refreshes the groups.

### Area notes

Frontmatter `type: "[[area]]"`. An ongoing sphere of responsibility with no
end state and no `^prj` task. `parent` names the area it sits under
(the [vault root](#vault-root), `"[[root]]"` by default, for a top-level area).
Root-level area notes are `@route` capture targets.

```yaml
---
type: "[[area]]"
title: Work
parent: "[[root]]"
---
```

Optional `summary:` describes the area's scope in one plain line.
Missing summaries are valid; `area_summary_long` and `area_summary_multiline`
warn above 140 characters or across lines.

The untyped vault root ends area ancestry: its `parent:` is ignored and it
never becomes a catalog row. With top-level areas, it hosts a `## Areas`
catalog of the whole forest. Areas with valid child areas host descendant
catalogs. Bob owns only the `> [!areas]` callout.
Contract: [Areas](../areas.md).

`ready_cap: N` (1–999) overrides the per-note Ready cap (default 5).
`off` or `false` disables it.
`task_refresh: N` sets the Ready review interval in days for tasks here
unless the task has its own `refresh` field.
Areas and projects can set a [clock default](#task-clock-tags-and-note-defaults)
with `offclock: true` or `false`. Blank or absent values inherit. Invalid
values resolve on-clock with `note_offclock_invalid`. A type filter can
also set the default.

```yaml
offclock_types:
  - MEET
```

A non-empty list beats the same note's `offclock:` (reported as
`note_offclock_shadowed`); the precedence rules below decide the clock. A scalar
`offclock_types: MEET` is a one-item list. Absent, blank, `null`, `~`, `[]`,
and all-blank lists inherit. Any other shape is invalid, resolves on-clock,
and is reported as `note_offclock_invalid` naming `offclock_types`. On other
note kinds both keys are ignored and reported as `note_offclock_ignored`.
Optional `project_name_aliases` lists extra capture/ref names for the stem.

Areas and projects accept `agent_instructions` as one string or a list of
one-line instructions. Bob includes instructions from every area and project
in the task's `parent` chain, nearest first. The text may be published. See
[Agent instructions](../agents.md#agent-instructions).

### Task clock tags and note defaults

| Spelling | Meaning |
| --- | --- |
| `#off` | Canonical explicit off-clock task tag; writers emit this spelling. |
| `#on` | Explicit on-clock override; it wins if an off spelling is also present, with a `clock_tag_conflict` diagnostic. |
| `#offclock`, `#off-clock`, `#untracked` | Deprecated aliases that remain readable. |
| `offclock: true` / `offclock: false` | Area or project default inherited on the task's root walk. |
| `offclock_types: [MEET]` | Area or project type filter: off-clock iff the task's effective type key is listed; wins over `offclock:` on the same note. |

On vault lines, clock tags are standalone ASCII-case-insensitive tokens,
outside code spans and Markdown links. A tag starts at the line or after
whitespace and ends at whitespace, the line end, or `] ) } : . , ; ! ?`.
Thus `#off/x`, `#office`, `#offclock` as a prefix of another token, `#one`,
and `#online` do not match. The aliases match as whole tokens too.

The first matching rule decides a task's clock:

1. `#on` on the task line means on-clock and wins a same-line conflict.
2. `#off` or a deprecated alias means off-clock. It beats `offclock: false`
   and beats an `offclock_types:` list that does not include the task's type.
3. Otherwise, the nearest area or project note on the root walk that declares
   a clock policy decides. A note with a non-empty `offclock_types:` list
   decides whatever its `offclock:` says: the task is off-clock iff its
   effective type key is listed, and any other type — or no type at all — is
   on-clock and stops the walk. Otherwise an `offclock: true|false` value
   decides: `false` stops the walk, and an invalid nearer value
   resolves on-clock instead of inheriting a parent value.
4. With no declaration, the task is on-clock.

The root walk starts at a valid task `[root:: NOTE]` target, otherwise at the
residence note, and follows the same 16-note, cycle-safe parent chain as task
type defaults. A canonical daily note contributes no default unless `[root::]`
retargets the walk. Other note kinds are traversed but do not declare a clock
default. Inherited tags are never written onto task lines. Obsidian shows an `off` chip after ledger Task Links whose task resolves off-clock, tagged or inherited ([Off-clock link chips](../off-clock-link-chips.md)).

See [Area Note](glossary.md#area-note) and [Inbox notes](#inbox-notes).

### Project notes

Frontmatter `type: "[[project]]"`. The `^prj` task states the completion
criteria. Capture `@route^block-id@` creates
`<route>_<block_id>.md` (hyphens in the id become underscores).

Verified create (`bob capture '@work^intake-flow@' 'Ship the intake flow'`):

```yaml
---
parent: "[[work]]"
template: "[[new_project]]"
type: "[[project]]"
status: wip
created: 2026-10-20T12:00:00+0000
---
```

```bob-task
- [ ] #task #prj Ship the intake flow #hide ^prj
```

While `^prj` is Blocked by its own open prerequisites or a future inline
`scheduled` date, every open resident is Blocked and tagged `#prj_is_blocked`.
`^prj` itself is never tagged. `bob projects sync` maps checked to
`status: done`, canceled to `status: canceled`, and a reopened terminal
project to `status: wip`. A project note may set optional `root: true` to
become its own root parent for Stats grouping; see
[R2 — Root parent](../pomodoro-homes.md#r2-root-parent).

`bob projects sync` lists direct child projects under each area's or project's
`## Projects`, using each child's `parent:` wikilink. `root: true` preserves
membership; `done/` and excluded directories do not participate.

```markdown
## Projects

> [!projects]
>
> - **[[work_intake_flow]]** — Ship the intake flow
> - 🗓️ **[[work_rollout]]** — Deploy the release
> - **Closed**
>   - ✅ **[[work_pilot]]** — Complete the pilot
```

Open rows sort case-insensitively by stem; closed rows sort newest closure
first, undated last. Glyphs: ready none, scheduled 🗓️, blocked ⛓️,
active without valid `^prj` ⚠️, done ✅, canceled ❌. The cleaned `^prj`
criterion follows the link when available. Bob owns only the callout.
`bob projects list` reports catalog problems; `sync` updates catalogs and lifecycle
in one guarded commit. Damaged callouts remain untouched (exit 1); safe edits can
commit. Capture also updates the parent's catalog transactionally. See
[Projects catalogs](../projects.md#projects-catalogs).

`bob projects cancel` cancels open resident tasks and descendant projects,
excluding event tasks and `[root::]` rows.
`bob projects reopen` restores canceled rows with untouched cascade Cancel Log entries.
See [Cancel and reopen](../projects.md#cancelling-a-project).

Contract: [Project Task Sync](../projects.md),
[Project Note](glossary.md#project-note),
[Project Task](glossary.md#project-task).

### Notebook notes

Frontmatter `type: "[[notebook]]"`. A task-free collection of note bullets,
optionally under `##` sections, that always hangs under an area, a project,
or another notebook. Lives at the vault root; capture routes are root stems.

```yaml
---
parent: "[[dev]]"
template: "[[new_notebook]]"
type: "[[notebook]]"
summary: Linux machine setup, shell shortcuts, and troubleshooting notes.
created: 2026-11-09T09:14:00-05:00
---
```

Title is the first H1 before the first bullet or `##` (wikilinks to display
text, emphasis stripped), otherwise the first `aliases:` entry, otherwise
the humanized stem. Owner is the nearest area or project on the parent
chain; root is the owner's Root Parent. Counts are column-zero note bullets;
`last_note` is the latest `[created::]` date. Areas and projects carry
generated `## Notebooks` and `## Albums` catalogs of the notebooks and albums
beneath them. Both use the shared host-catalog engine: bob owns the callout
bytes; Bryan owns their position. `docs/records.md` owns album catalog rows,
sync, and section protection.

Contract: [Notebooks](../notebooks.md).

### Idea notes

Frontmatter `type: "[[idea_note]]"`, with no second type. It holds the parked
tasks of one area or project: open tasks that are Blocked and have a priority.
The two notes link to each other.

```yaml
# sase_ideas.md
parent: "[[sase]]"
type: "[[idea_note]]"
```

```yaml
# sase.md
idea_note: "[[sase_ideas]]"
```

It is storage, not a home: its tasks belong to the owner for home, clock, task
type, and Stats. Contract: [Idea notes](../idea-notes.md).

### Prose notes

Frontmatter `type: "[[prose]]"` marks authored prose; legacy `[[article]]`
works. Optional `title:` supplies the Prose Card's display title
before aliases or the file stem; a required one-line `summary:` (at most 140
characters) supplies its dek. The formatter changes neither.
See [Prose notes](../prose.md) and the
[Prose Card](https://bobs-org.github.io/reference/plugins/prose-card/).

Extracted prose notes record `extracted_from: "[[owner]]"` and
`extracted_heading:`; `inline` absorbs both. A note without provenance inlines only
into a hand-written stub. See [Prose sections](../prose.md#prose-sections-extract-and-inline).

### Album notes

Albums are vault-root `type: "[[album]]"` notes. The stem names the folder
and route. `record.noun` names the kind.
Choices accept `label`, `parent`, and `description`; records store keys, not paths.
`walk_by` groups walks, `index_group_by` groups the index,
`index_by` / `index_facets` control subgroups and facets, and
`prose` names [its note](../records.md#prose-albums).

With its `parent` set to the [vault root](#vault-root) (`"[[root]]"` by default),
a [root album](../records.md#root-albums) needs
exactly one of these fields, marked `required: true`, with a single value
and no default. Walks group by that field unless overridden.

- `area` (`values: area`) links to a non-inbox area.
- `root` (`values: root`) also accepts projects that are their own root.

`bob albums sync` repairs `[!records]` indexes, owner `[!albums]` catalogs,
and record walks in one guarded commit.
`bob albums create PARENT STEM -n NOUN -s SUMMARY` creates an album,
Base, and catalogs. `title` wins over H1, alias, or stem;
`bob albums tidy` migrates H1 titles.

Contract: [Albums and record notes](../records.md).

### Album tracks

Tracks collect records in `type: "[[track]]"` pages at
`<album>/tracks/<field>/<ancestor keys…>/<key>.md`; root choices omit ancestors.
The album's top-level `tracks` selects all Choices fields (`true`, default),
listed fields, or none (`false`).
`parent` links to the parent track or album; `album`, `track_field`, and
`track_value` identify membership. The choice description supplies `summary`.
Parents include descendant records. Only `bob albums sync` generates tracks;
hand-edited pages stay unchanged. Record inventories and task scans exclude tracks.

Contract: [Album tracks](../records.md#album-tracks).

### Record notes

Records live at `<album>/<stem>.md` with `type: "[[record]]"`,
`parent: "[[<album>]]"`, `title`, schema fields, `created`, and no `#`
title heading. Bullets live under `## Notes`. The album's
`record.dated_notes: true` stamps new first-level notes as
`- *YYYY-MM-DD HH:MM* — body`; valid stamps remain verbatim.
Obsidian shows stamps as shorthands
([contract](../date-marks.md#stamps)).
`YYYY-MM-DD: body` backdates to `00:00`;
`YYYY-MM-DD HH:MM: body` preserves the minute. [Agent runs
sign](../records.md#agent-signed-notes) `*STAMP · 🤖 HOST.NAME*`. Nested notes
stay unstamped, except [answer details](../questions.md#the-record) with
another time or author.

The first body line [links](../records.md#record-walk) previous/album/next
in walk order. A lone record links only to its album. Sync repairs missing
and stale lines, leaving damaged lines untouched.

Capture's `@album/` creates records; `@album/stem` updates them. Writes refresh
indexes; creates refresh walk lines. Tidy nests answer details, converts
date-colon notes, removes empty Notes sections and redundant H1s.

Contract: [Albums and record notes](../records.md).

### Bank notes

`bank.md` is path-canonical, untyped, and taskless; `parent: "[[cash]]"` is
display-only, not Area ancestry. `@bank` refuses task capture; money tasks use
`@cash`; the subscriptions album stays under `cash`. Month notes use
`bank/YYYY-MM.md` (`type: "[[bank_month]]"`, `parent: "[[bank]]"`,
`month: YYYY-MM`); the filename decides, and other `bank/` files are ignored.

Each month note is a statement: one `##` heading per day, oldest first,
canonical `## Thu Nov 12` (also `Nov 12`, `2026-11-12`, `2026-11-12 Thu`).
Bank rows are top-level checkbox lines whose body starts with a `$`
amount. `[ ]` is waiting and `[x]` is acknowledged. Rows never carry
`#task`. Empty stubs `- [x] $` are ignored. Totals are drawn, never
written. `bob bank check` lints the hub, the `bank:` mapping, month notes,
and rows. Daily ritual:
[Acknowledge bank transactions](../guides/acknowledge-bank-transactions.md).

Contract: [Bank](../bank.md).

### Task archives

`bob task archive` pairs a live source with
`done/<source-parent>/<stem>_done.md`. The source's `done_tasks` link names
the archive; the archive has `type: "[[done]]"` and a `parent` link back.
Reciprocal metadata takes precedence over filenames, and unambiguous archive
pairs follow source renames.

By [default](configuration.md#archive), each eligible area or unfinished
project keeps the ten most recent eligible top-level tasks closed today
or in the preceding six days, or all if fewer qualify. Older and excess
blocks move with their children under `## YYYY-MM`.
Undated closures move under `## Undated`. Future-dated blocks stay.
`--threshold N` requires at least N selected blocks per note. Bob removes
exact copies already archived and repairs links across the vault.

`bob task restore` moves selected closed blocks back to their bound source
or an explicit destination. They remain closed unless `--reopen` is supplied.

Contract: [Task archive and restore](../task-archive.md).

### Inbox notes

Inbox files are the vault's `inbox.md` and area notes whose `parent` resolves
directly to it. The picker also marks capture's default `mac_inbox.md`
as an inbox even without area frontmatter. [Move destinations](../task-move.md#refusals-and-placement)
must be areas or open projects.

Keep tasks default to `gkeep_inbox.md`
(`gkeep.target`) unless a [`#+name` tag](../gkeep.md#tags) selects an
area or project. `ready_cap: off` exempts an inbox from the Ready cap.
An unstamped Ready task normally appears in NEW.

Ordinary capture does not create a `## Tasks` heading or an area/project
type. Missing target notes are created when needed.

Contract: [Inbox File](glossary.md#inbox-file).

### Day notes and the Pomodoro ledger

Path `<bob-dir>/YYYY/YYYYMMDD.md` for Bob's current date, selected by the
configured `timezone` or the host timezone, or `BOB_DAY_FILE` when set.
The ledger is the `## Pomodoros…` section up to the next `## `
heading.

```markdown
---
parent: "[[2026/2026-W43]]"
---
# Daily note

**Headline:**

## Pomodoros

- [ ] (**1200-1215** [t:: 15m]) — WORK
	- [[work#^outline]]
- [ ] () — LATER
```

The optional `**Headline:**` line sits in the preamble (after frontmatter,
before the first `## ` heading): the day's **Daily Headline**, one
Bryan-written sentence naming the result that would make the day count.
bob, plugins, the Mac app, and agents never write it (a vault-wide link
repair such as `bob task archive` may update a link inside it like any
other link), and editing it never changes a task's lane, Today membership,
freshness, priority, or schedule. An empty or missing slot is valid. Parse
looks only at the preamble, skips fenced blocks, matches `**Headline:**`
or `**Headline**:` ASCII-case-insensitively, joins soft-wrapped
lines, and stops at a blank line, list item, heading, fence,
or another bold `**Label:**`; the first non-empty Headline wins. Screens
show a flattened `display` form (wiki-link aliases, Markdown link labels,
emphasis stripped) on the week note's Days table and strip, in
`bob periods show` / `brief` day rows, and atop the Bob Mac Capture idle
agenda (`bob capture-pomodoros --tasks`).

Column-0 checkbox items are Pomodoro entries: a timespan is a timed
session and `()` a placeholder. `[t:: Nm]` (or the legacy stopwatch) marks a
worked session; `[off:: Nm]` records an off-clock one whose time stays out of
Worked metrics. A bare historical timed row without either key is classified
from its span and gains `[off:: Nm]` when retimed; with both keys `[t::]`
wins and writers remove `[off::]`. An optional ` — NAME` suffix names it. Child bullets that are exactly one Task Link are
that session's queued work, rewritten by session operators (`=`, `+N`,
`++N`, `x`).

### Events section and Event Tasks

A canonical daily note may place one `## Events` section above
`## Pomodoros`. Its rows describe that local day's calendar commitments. Bob
recognizes an **Event Task** only inside this section of a canonical daily
note: a checkbox task whose description starts with a 24-hour
`**HHMM-HHMM**` span, optionally after a `#task` tag. Hand-written rows
qualify too; Google Calendar is not required.

```markdown
## Events

*↻ synced 14:05 · [you@example.com](https://calendar.google.com/calendar/r/day/2026/10/30?authuser=you%40example.com)*
- [x] #task **0800-0830** Product interview [root:: job] [type:: MEET]  [completion:: 2026-10-30] ^product-interview
- [*] #task **1830-1900** Dentist [root:: body] [type:: MEET] ^dentist
	- Bring insurance card
- **all day** School holiday
- **0915-1000** Toddler class · *maybe*

## Pomodoros

- [x] (**0800-0830** [t:: 30m]) — MEET
  - 🍅 ~~[[#^product-interview]]~~
- [ ] () — MEET
  - [[#^dentist]]
```

The span is local to the daily note's `timezone:` (or the host timezone).
Hours are `00`–`23` and minutes are `00`–`59`; an end earlier than
the start crosses midnight. Context rows have no checkbox, so they
are not Event Tasks. A standalone `#off` tag (deprecated aliases `#offclock`,
`#off-clock`, and `#untracked`) marks an Event Task off-clock; `#on` is an
on-clock override. Untagged Event Tasks inherit the area or project clock
policy (`offclock:` default or matching `offclock_types:` list) through
their `[root::]` walk. A session is off-clock only
when it links at least one task and every link resolves off-clock; unresolved,
unlinked, or mixed links stay worked. An Event Task may carry
`[root:: NOTE]` to attribute its Pomodoro time to that area or project;
`[type:: MEET]` is needed only when the root's suggested task type is not
already `MEET`. Link an Event Task with its local block link under a Pomodoro.
Starting that `MEET` writes the linked event span and records an off-clock run
with `[off:: Nm]`: [MEET starts follow the
calendar](../capture.md#meet-starts-follow-the-calendar).

`bob gcal sync` writes rows after a blank line and an Events stamp (account and
time). Event Tasks carry a `📅` link (adoption key), optional `📹` join and
`📍` maps `[emoji](url)` badges, `#off`/`#on` (deprecated aliases accepted),
`[buffer:: -30m +15m]` when buffered (widening occupied spans while bold keeps
meeting time), `[root::]`, `[type:: MEET]` when needed, and a unique `^block-id`.
Non-primary calendars prepend their mark (`- **all day** 🎂 …`). Descriptions
land as flat child bullets led by `↤`/`↦` buffer reasons
([Description bullets](../gcal.md#description-bullets)). Context rows carry
`**all day**` or `**HHMM-HHMM**`, optional `· *day N of M*`/`*maybe*`/`*free*`,
and `📅`, without `#off` or `[buffer::]`. Open MEET links show `[*]`; rows
first synced after end show `[x]` with `[completion:: YYYY-MM-DD]`. Titles
escape `#task`, `^id`, `%%`, `::`, `🔁`, Tasks emoji, and leading markers, and
strip resolved `@route` and off-clock aliases.

Contract: [Event Task](glossary.md#event-task), [Bob Gcal](../gcal.md#sync).

A `+` separates types within a name. The
type catalog comes from canonical daily notes, with hide/color
preferences in `.bob/themes/<host>.jsonl`. Hiding affects Recent suggestions;
the ledger and its history remain intact.

Each daily note also templates a `^gtd` task for review chores, carrying
`[root:: gtd]` so morning review time attributes to the `gtd` area, which the
built-in `review_time` metric counts. The row still links `[[gtd_daily]]`,
the PRE/POST checklist it stands for.
Canonical daily-note Next tasks are the R9 carve-out from sticky lanes.

Contract: [The ledger](../plan.md#the-ledger), [Pomodoro](glossary.md#pomodoro),
[Pomodoro homes](../pomodoro-homes.md), [Task types](../task-types.md).

### Snoozed section

A daily note may end its ledger with one trailing `## Snoozed` section of
later-today Task Links. Active rows are `- **HHMM** <block link>` at
column 0; children are its notes, and woken rows are struck. Only exact
rows execute. Writers leave the bytes untouched, except `bob task archive`
link repair.

Contract: [Snoozed tasks](../snooze.md).

### Gaps section

The optional `## Gaps` holds `- **HHMM** TEXT` annotations and childless
`- **HHMM**` placeholders for settled noteworthy gaps. Pins never affect totals.
Capture/reconcile move covered annotations to the remaining gap; annotations
with no gap stay. `bob gaps sync` adds and prunes empty placeholders.

Contract: [Gap Notes](../gap-notes.md).

### Reference notes

Generated under `ref/` with `type: "[[ref]]"`. Nested library PDFs also
carry `ref_type` from `lib/<ref_type>/`. Pipeline fields
(`source_pdf`, hashes, highlight counts) are command-managed. The reading
task is `#task #ref`: in-note `^ref` for v1, a parent area/project/inbox task
for v2, or a book project's `^prj`.

```yaml
---
type: "[[ref]]"
parent: "[[work]]"
title: Example paper
ref_type: papers
status: ready
source_pdf: "[[lib/papers/example.pdf]]"
---
```

Optional `summary:` supplies the Ref Card subtitle. `agent` names the
[synthesis agent](../highlights-create.md#recapture). Optional `agent_url`
links to its hosted page.

```bob-task
- [ ] #task #ref [[lib/papers/example.pdf]] #hide ^ref
```

URL capture with a named parent queues a job. Its worker creates the PDF,
then attempts intake into `lib/` and `ref/`; only filed notes enter `bob ref list`.
`bob ref scan --intake-only` retries intake; full scans also synchronize annotations.

When a capture saves Markdown, `source_markdown` is a vault-relative plain
path to `.bob/ref-sources/<ref_type>/<stem>--<hash12>/source.md`, alongside
its `code.json` catalog. It is not a wikilink. The source bytes are
write-once; renaming preserves the path. Without the pointer, no source is attached.
`bob ref code` and `links` read this store; see
[Saved Markdown](../highlights-create.md#saved-markdown).

The `<!-- highlights:begin -->` / `<!-- highlights:end -->` region is
generated. Authored notes belong outside it. Quotes use `**…**` underline
emphasis and stable `^h-…` IDs. Removed annotations retain IDs as tombstones;
previously published merged highlights leave redirects; absorbed underlines redirect only
when a vault link or stub needs them.

Highlights comments/sticky notes declare sections with first-nonempty-line
`# Name`; edge `@name`/`#name` on non-task lines joins them. Managed headings/cards
use `^s-…` anchors. Full scans update grouping; see
[Annotation sections](../highlights-ref-sync.md#sections-and).

Contract: [Reference library](../ref.md),
[Highlights Reference Note Sync](../highlights-ref-sync.md),
[Reference Note](glossary.md#reference-note).

#### Book projects

Filing `ref_type: books` creates `book_<id>.md`; `bob ref create -W/--whole-book`
selects a single reading task instead. `<id>` is the reference ID.

| Stored element | Form |
| --- | --- |
| Project | `type: "[[project]]"`, `task_type:` from `plan.reading_type`, `archive_keep: off` |
| Reading task | `#task #prj #ref`, first wikilink names the reference, trailing `^prj`; hidden while chapters are open |
| Chapter tasks | `#task #chapter`, IDs like `^ch-01`; each after the first depends on its predecessor |
| Reference residence | `parent: "[[book_<id>]]"`, embed `![[book_<id>#^prj]]` |
| Outline | `source_chapters:` path to immutable `chapters.json` under `.bob/ref-sources/books/` |
| Chapter catalog | Bob-owned `## Chapters` with `[!chapters]`; progress is computed, never stored |

Without a confident outline, birth creates zero chapters and an unhidden
`^prj`. Finishing requires explicitly closing `^prj`.
See [Books](../books.md).

### Period notes

Daily notes belong to ISO weeks (Monday–Sunday), quarters, week-years,
`all_time`, and the vault root. Folders use the calendar year; `YYYY` is the
ISO week-year. Quarters group weeks 1–13, 14–26, 27–39, 40–52/53.

| Period | Path | Parent |
| --- | --- | --- |
| Week | `YYYY/YYYY-Www.md` | Its quarter |
| Quarter | `YYYY/YYYY-Qn.md` | `YYYY.md` |
| Year | `YYYY.md` | `all_time.md` |
| All time | `all_time.md` | Vault root (`root.md` by default) |

Period notes use `type: "[[day]]"` and hold no tasks. `bob periods ensure`
creates or fills stubs; `bob periods draft` drafts summaries and `## Review`
(except All time). Intentions, reflection, and Notes are user-owned. See
[Period notes](../periods.md).

### Vault root

The [vault root](https://bobs-org.github.io/reference/plugins/root-card/) is
the untyped, parentless, taskless hub at the top-level note named by
[`vault.root_file`](configuration.md#vault) (`root.md` by default). Identity
is exact `<root_file>.md` (nested namesakes never match; stray `type:` is
ignored); `@<root_file>` refuses tasks (`root_holds_no_tasks` → `@mac_inbox`).

Rename steps:

1. Pause writers and capture (close Obsidian outside the rename, hold vault sync, avoid `bob nightly`).
2. Move the note to `<new>.md` and retarget child `parent:` links, `all_time.md`, and templates.
3. Sync all hosts and confirm no conflicts.
4. Set `vault.root_file: <new>` in `config.yml` on each host.
5. Reload Obsidian and restart Bob Mac Capture.
6. Verify with `areas list|check`, `areas|albums sync -d`, `props show`, and `capture -d "@<new> test"`.

**Warning:** after switching off `root`, a stale `@root` capture targets top-level `root.md` and can create a note.

### Mail notes

Saved Gmail threads use `type: "[[mail]]"` and default to
`mail/YYYY/YYMMDD_subject_slug.md`, dated from the first message in the
configured timezone. Filename collisions add `_2`, `_3`, etc. Identity is
`gmail_account` plus `gmail_thread_id`; refresh keeps the original path.
After `messages`, Bob writes `turn` (`yours` when the newest counted message is
theirs or a bounce, `theirs` when Bryan wrote last) and `turn_since` (that
message's local time), omitting both when nobody has moved or the order is
unknown. The root `mail.base` adds Waiting-for-reply (`turn: theirs`) and
Archived-by-Bob (nonempty `gmail_archived`) views, newest first. An archived thread's note carries
`gmail_archived` (its newest still-owned receipt's archive time) plus one
managed banner line above the first card.
Messages stay inert inside Bob's managed region; user notes live outside
it. Tasks link to the mail note rather than copying its body.
Local compose notes and Reply
sections supply outgoing drafts. See [Bob Gmail](../gmail.md) for ownership,
attachments, and confirmed sending.

## Directory tree

Default paths relative to the vault root.

```text
vault/
├── inbox.md                 # triage root (counts as an inbox file)
├── mac_inbox.md             # default capture target (area / inbox)
├── gkeep_inbox.md           # default bob gkeep pull target
├── gmail_inbox.md           # default bob gmail sync inbox
├── work.md                  # area note; @work
├── work_intake_flow.md      # project note from @work^intake-flow@
├── work_notes.md            # notebook owned by work.md
├── eat.md                  # album declaring record.noun: restaurant
├── eat/ramen_nagi.md        # record owned by eat.md
├── 2026/20261020.md         # daily note / Pomodoro ledger
├── 2026/2026-W43.md         # ISO week note
├── 2026/2026-Q4.md          # 13-week quarter (plus W53 in Q4)
├── 2026.md                 # ISO year note
├── all_time.md             # period-tree root beneath the vault root
├── root.md                 # vault root (default; set by vault.root_file): untyped, parentless, taskless hub
├── dash.md                  # dashboard (not a capture route)
├── done/                    # bob task archive
├── ref/                     # generated reference notes
│   └── papers/example.md
├── mail/2026/               # saved mail and local compose notes
├── agents/2026/             # agent notes
├── lib/                     # library PDFs (configurable)
│   └── papers/example.pdf
├── xlib/                    # host-local intake queue
├── img/                     # imported images
├── vid/                     # imported MP4, MOV, WebM, and MKV videos
├── file/                    # other imported files and clipboard snippets
├── _generated/ref-files/    # local files copied for PDF links
├── _conflicts/              # changes vault-sync set aside: copies, log, journal/
├── _templates/              # skipped by lane queries
├── .bob/                    # machine data; never scanned as notes
│   ├── snapshots/           # kept note and album source files
│   ├── prose-snapshots/     # kept prose versions
│   ├── ref-sources/         # write-once saved Markdown + code.json catalogs
│   ├── themes/              # synced per-host theme preference journals
│   ├── relations/           # synced per-host relation-label preference journals
│   ├── gmail/               # synced per-host Gmail receipts, without message bodies
│   ├── note-queue/          # synced per-host changes to notes that wait for the Mac
│   └── attachments/         # synced per-host attachment origin journals
└── .obsidian/plugins/       # installed community plugins, including Bob's
```

| Path | Required? | Override |
| --- | --- | --- |
| Vault root | Yes, an existing directory | `BOB_DIR`, `--bob-dir` |
| `YYYY/YYYYMMDD.md` | Needed for session capture and Today | `BOB_DAY_FILE` |
| `mac_inbox.md` | Created on first default capture | `@route`, `@@route`, `--route` |
| `ref/`, `lib/`, `xlib/` | Needed for the reference library | `bob ref` configuration |
| `gkeep_inbox.md` | Needed for Keep drain | `gkeep.target` |
| `mail/`, `gmail_inbox.md` | Created by Gmail save/compose and label sync | `gmail.folder`, `gmail.sync.inbox` |
| [`agents/`](../agents.md) | Created by agent binding | `agents.folder` |
| Period notes | Created by `bob periods ensure` | Fixed paths in the period tree |
| `done/` | Created by archive | none |
| Record folders | Created on first record write | Album stem |
| `.obsidian/plugins/obsidian-tasks-plugin/data.json` | Needed for Dataview Tasks and Blocked writes | none |
| `.obsidian/plugins/dataview/data.json` | Optional; read by `bob query` rendering and snapshot inline-query detection | none |

Note scans skip `.bob/`. [Snapshots](../snapshots.md#the-stores) keep source
versions. [Reference sources](../highlights-create.md#saved-markdown) preserve
the Markdown prepared for a PDF. [Carried files](../highlights-create.md#local-file-links)
keep local PDF links usable.

`.bob/gmail/<host>.jsonl` holds body-free Gmail receipts, one JSON object
per line with `v`, `ts`, `host`, `kind`, and `value`. Sync enrolls by
identity (`account`, lowercase hex `thread_id`): `gmail.filed` carries
`note`, `task_file`, `via` (`route`|`inbox`|`problem`), and optional
`route`; `gmail.adopted` carries `note` and `task_file`; `gmail.refiled`
carries `note`, `task_file`, and `route`; `gmail.route_conflict` carries
`note`, `task_file`, `label`, and `dest_file`; legacy `gmail.pulled`
carries `inbox` and `note` and is read-only. `gmail.save` receipts carry
`note`, `created`, and `added`. Archive adds `gmail.archive_enabled`,
`gmail.archive_observed`, `gmail.archive_closed` (frozen IDs, note, tasks,
label), `gmail.archived` (`message_ids`, label), `gmail.kept` (`reason`),
`gmail.let_go` (`message_ids`, label), and `gmail.restored` (the exact saved
message IDs, recorded label identity, and matching archive event); full
fields, reasons, and errors in [Archive on close](../gmail.md#archive-on-close).
Values never contain bodies, snippets, or subjects. See [Bob Gmail](../gmail.md#sync).

`old_lib/` is the archival predecessor of `lib/`. Ordinary capture routes
select root-level notes: `@work` writes `work.md`. Album record routes also
address `<album>/<stem>`. Other nested notes are reached with path-aware
`&` / `*` (`&projects/foo:bar`).

Contract: [Reference library default paths](../highlights-ref-sync.md#default-paths).

## Related

- [Your first Bob day](../start/first-bob-day.md)
- [Capture syntax](capture-syntax.md)
- [Plan budget, Today, and lanes](../plan.md)
- [Task freshness](../freshness.md)
- [Task dependency links](../task-dependencies.md)
- [Task Status Hooks](../task-status-hooks.md)
- [Project Task Sync](../projects.md)
- [Today marks](../today-marks.md)
- [Task link marks](../task-link-marks.md)
- [Date marks](../date-marks.md)
- [Blocked-reason marks](../blocked-marks.md)
- [Pomodoro homes](../pomodoro-homes.md)
- [Reference library](../ref.md)
