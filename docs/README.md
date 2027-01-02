# Command guides

The public site at <https://bobs-org.github.io/> is the reader front door:

- [Get started](https://bobs-org.github.io/start/)
- [Guides](https://bobs-org.github.io/guides/)
- [Understand](https://bobs-org.github.io/concepts/)
- [Reference](https://bobs-org.github.io/reference/)
- [Develop](https://bobs-org.github.io/develop/)

Start with [Getting started](getting-started.md) for vault settings, a first
capture and session, and command effects. The [root README](../README.md) is
a short GitHub front door. The table below lists the in-repo behavior
contracts.

For daily work, read [Capture](capture.md), [Plan and Ready caps](plan.md),
[Freshness review](freshness.md), and [Daily Stats](stats.md). For the
Obsidian interface, read [Dashboard navigation](dashboard.md) (including
the STATS page), the [Task Card](projects.md#task-card),
[task date marks](date-marks.md), [task tag marks](task-tag-marks.md),
[task link marks](task-link-marks.md), [Today marks](today-marks.md), and
[blocked-reason marks](blocked-marks.md).

For reading, start with the [reference-library guide](ref.md). Import material
with [`bob ref create`](highlights-create.md), or save bare links with
[`bob capture`](capture.md#saving-links-to-your-reading-queue). Background jobs
create PDFs, then attempt intake: filing PDFs and creating reference notes.
[`bob ref scan --intake-only`](highlights-ref-sync.md#intake-only-scan) retries
queued intake; full scans also synchronize annotations. The
[job guide](ref-jobs.md) explains progress, failures, and recovery.

<!-- BEGIN GENERATED: contract table -->
| Guide | What it covers |
| --- | --- |
| [prose.md](prose.md) | `bob prose` formatting, list, outline, adopt, extract, inline, and ArticlePlan/ProseConversion JSON; `bob articles` remains an alias |
| [capture.md](capture.md) | Capture grammar, JSON, and picker commands (`bob capture`, parse, complete, discovery) |
| [completion.md](completion.md) | Shell completion: the runtime model, protocol 1, and what completes |
| [dataview.md](dataview.md) | `bob query` Dataview and Tasks |
| [dashboard.md](dashboard.md) | Dashboard Review / Work / Browse navigation and collection pages |
| [date-marks.md](date-marks.md) | Task date marks and note/log stamp shorthands: calendar-label display contract for canonical task dates, recurrence rules, and stamps |
| [blocked-marks.md](blocked-marks.md) | Blocked-reason marks: display contract for the reason a Blocked checkbox shows, plus conformance vectors |
| [freshness.md](freshness.md) | Task review queue, confirmation dates, recurring occurrences, returning tasks (ticklers), due email tasks, tasks with a waiting agent, reading tasks, and JSON schema 19 |
| [walks.md](walks.md) | `bob walks` s/t/w/a/b attention report, labels, JSON schema 1, and conformance vectors |
| [getting-started.md](getting-started.md) | Vault requirements, first capture/session, command effects, and troubleshooting |
| [gcal.md](gcal.md) | `bob gcal` Google Calendar events as daily-note Event Tasks |
| [gcal-acks.md](gcal-acks.md) | `bob gcal ack` review queue, warning tag ownership, receipts, stale notices, and JSON |
| [gcal-notes.md](gcal-notes.md) | Private event notes: Bob-only description grammar layered over Google Calendar events |
| [gkeep.md](gkeep.md) | `bob gkeep` Keep inbox drain into tasks or inline reference clips |
| [gmail.md](gmail.md) | `bob gmail` Gmail threads as inert mail notes, linked from tasks |
| [highlights-clip.md](highlights-clip.md) | Web article and collection capture into Highlights intake PDFs |
| [highlights-create.md](highlights-create.md) | `bob ref create` reading copies of vault notes, Markdown, PDFs, and URL collections |
| [highlights-ref-sync.md](highlights-ref-sync.md) | `bob ref` PDF intake and reference notes |
| [obsidian-sync-exclusions.md](obsidian-sync-exclusions.md) | Historical: Obsidian Sync folder-exclusion semantics, kept for reference now that the vault syncs through git only |
| [plan.md](plan.md) | Plan budget, Today, and lanes definition, `bob plan` JSON, lints, and conformance examples |
| [plugins.md](plugins.md) | `bob plugins` list and vault deploy |
| [projects.md](projects.md) | `bob projects` `^prj` lifecycle and schedules |
| [pomodoro-homes.md](pomodoro-homes.md) | Derived Pomodoro homes, labels, chips, hues, and JSON contract |
| [task-types.md](task-types.md) | Task type catalog, hues, hide journal, `bob types`, and JSON |
| [randomize.md](randomize.md) | `bob task reroll` bulk re-roll of due prioritized tasks |
| [periods.md](periods.md) | Period notes: ISO weeks, quarters, years, all time, scaffolds, `bob periods ensure/list/migrate`, problems, nightly, and JSON |
| [ref.md](ref.md) | Reference lookup, reading state, the Obsidian Reading Board, Today linking, renaming, JSON, and migration/rollback |
| [ref-jobs.md](ref-jobs.md) | `bob ref jobs` background capture progress, worker, fallback, and recovery |
| [stats.md](stats.md) | Daily Stats metrics, `bob stats`, JSON, the v1 review journal, and the Obsidian Stats page |
| [gap-time.md](gap-time.md) | Gap Time: the day-span engine, `day_span` JSON, and the read-only untracked-time contract |
| [task-dependencies.md](task-dependencies.md) | Task dependency links: Depends-On line, BLOCKS mirror, frozen MOVED record, successor offers, project-dependency contract, plus conformance vectors |
| [task-relations.md](task-relations.md) | Task relations: directed LINKS edges, the generated LINKED FROM mirror, inert text mentions, `~` / `~~` capture, and closing labels that move dependents |
| [task-move.md](task-move.md) | `bob task move` selection, preservation, link repair, guarded writes, and sync behavior |
| [task-archive.md](task-archive.md) | `bob task archive` eligibility, holds, pairing, link repair, guarded writes, preview, JSON, and Git behavior |
| [task-merge.md](task-merge.md) | `bob task merge` folding tasks into a task, drawer, record, notebook, or section, merge labels, and guarded writes |
| [task-split.md](task-split.md) | `bob task split` promoting bullets into tasks, stubs, mentions, and conformance vectors |
| [task-status-hooks.md](task-status-hooks.md) | `bob task reconcile` Pomodoro-driven task status |
| [task-link-marks.md](task-link-marks.md) | Task link marks: status rings on links to tasks and diamonds on links to requirements, in Live Preview and Reading view |
| [task-tag-marks.md](task-tag-marks.md) | Task tag marks: the teal hash glyph that replaces the `#task` pill; explicit types render as colored `#TYPE` |
| [today-marks.md](today-marks.md) | Today marks: a display-only tomato on task lines linked under today's open Pomodoros |
| [frees-marks.md](frees-marks.md) | Frees marks: a quiet `🔑 N` after Task Links in today's ledger whose task is the last blocker of N open tasks |
| [keep-moving-marks.md](keep-moving-marks.md) | Keep-moving marks: a quiet `⏭ N` after the last planned Task Link of a project, forecasting the Keep ‹N› moving picker |
| [vault-git-sync.md](vault-git-sync.md) | Git-only Bob vault sync operations, triggers, block merges, the note queue, Keep receipts, and the Stats review journal |
| [command-catalog.md](command-catalog.md) | Command catalog protocol: `bob __catalog --protocol 1` handshake, fields, inclusion, and coverage |
| [decay-ladder.md](decay-ladder.md) | Decay ladder live verification: isolated Obsidian e2e for keeps, the rung-aware card, step, stay, drop, undo, and batch skip |
| [off-clock-link-chips.md](off-clock-link-chips.md) | Off-clock link chips: the Event Task `off` chip after ledger Task Links whose task resolves off the clock, tagged or inherited |
| [event-link-times.md](event-link-times.md) | Event link times: the Event Task's time pill beside ledger Task Links that point at it |
| [attachments.md](attachments.md) | Attachment origin journal, resolution states, `bob attachments import` / `origin`, and `%c` recording |
| [mail-link-marks.md](mail-link-marks.md) | Mail link marks: the display-only reply badge, no-reply pill, and Also-replied tooltip pip on Gmail-watched tasks |
| [records.md](records.md) | Albums and record notes: list/check, album create/sync/update, owner catalogs, schemas, record capture/update, and guarded writes |
| [areas.md](areas.md) | `bob areas` list and check, nested `## Areas` catalogs, JSON, and findings |
| [notebooks.md](notebooks.md) | `bob notebooks` list, check, sync, and create, the generated Notebooks catalog, JSON, and teaching refusals |
| [bank.md](bank.md) | Bank hub, month notes, row grammar, reports, acknowledgements, guarded OFX/CSV imports, journal, and JSON |
| [tick.md](tick.md) | `bob tick` ordered background work, cadence, gates, and results |
| [log-recall.md](log-recall.md) | Vault-derived phrase history from Schedule, Work, Rotten, and Cancel Logs, including `bob logs list` and shared client behavior |
| [task-requirements.md](task-requirements.md) | Task requirements: recognition, derived state, layout, rendering, authoring, carry, card, promotion, migration, and vectors |
| [props.md](props.md) | Note properties: ordered frontmatter inventory, ownership roles, guarded `bob props show` / `update`, undo, and JSON |
| [task-drawers.md](task-drawers.md) | Task drawer headers: dual recognition, identity, Notes home, Obsidian trays and typing, limited title round-trip, source ranges, and marker JSON |
| [mail-close-card.md](mail-close-card.md) | Mail Close Card: the shared Gmail Task close model, copy, digest vectors, and per-surface confirmation contract |
| [meeting-notes.md](meeting-notes.md) | `bob ref meet` meeting notes as a `meetings` reference, with recap ownership, overwrite, and queue |
| [snooze.md](snooze.md) | Snoozed tasks: later-today Task Links, the ## Snoozed row grammar, the injected zoned time grammar, resolved-state classification, live_targets, and conformance vectors |
| [snooze-marks.md](snooze-marks.md) | Snooze marks: the display-only alarm clock, woken pill, Snoozed row paint, heading summary, day card pill, plan chip, and SM-* conformance vectors |
| [task-anatomy.md](task-anatomy.md) | Task anatomy: closed role model for every list line under a #task, TA vectors, marker grammar, and the guarantee that only note bullets wear the default dot |
| [gap-notes.md](gap-notes.md) | Gap Notes: pin-keyed annotations saying what filled each gap, the ## Gaps row grammar, writer rules, configuration, and conformance vectors |
| [books.md](books.md) | Book projects: chapter tasks, chapter sources, reading state, gestures, catalog upkeep, and moves |
| [task-instants.md](task-instants.md) | Task birth and close minutes: created_at/closed_at storage, field grammar, placement, validity codes, resolver, placement helper, witness rule, and TI/TM/TP/TR vectors |
| [agents.md](agents.md) | Agent notes and machine capacity: the `agents/<YYYY>/<stem>.md` species, v1 frontmatter, states, Bob-managed region, inert agent text, the `bob agents bind` task-line writer and dispatch claims, `bob agents capacity` gateway polling and cache, the `bob agents requests` contract, the `agents.writer` pin, the `bob agents anchor` writer, the `bob agents place` machine pick, the `bob agents refuse` warning row, the `bob agents today` links, and `bob agents` JSON |
| [snapshots.md](snapshots.md) | Keep and print versions with `gs` or `bob snapshots`, compare reading copies with live notes, and recover exact matches from vault Git |
| [recurring-tasks.md](recurring-tasks.md) | Recurring tasks: the recurrence rules Bob understands, Bob's shorthand, Tasks 8.7.0 golden vectors, Done/Skip/Stop planning, the pristine reopen reversal, and the refusals that name the rule |
| [task-todos.md](task-todos.md) | Task TODOs: what counts as an unfinished TODO in a task, how it is shown, when Bob asks before arming one, and the shared TT, TC, and TR vectors |
| [questions.md](questions.md) | Question tasks: the `questions:` switch, what counts as a question, its protected type, its one answer and the record it is filed as, `bob questions`, the filing form, refusals, and JSON |
| [conflicts.md](conflicts.md) | `bob conflicts`: what counts as a conflict, how to answer one and undo that, reminders, and the JSON contract |
| [task-templates.md](task-templates.md) | `bob templates`: named capture drafts in the config, date names, adding what is missing, what `check` refuses, and JSON |
| [task-demote.md](task-demote.md) | `bob task demote` returning a task to a requirement or note, preview, guarded writes, refusals, JSON, and conformance vectors |
| [idea-notes.md](idea-notes.md) | Idea notes: the note that holds an area's or project's parked tasks, its two links, who owns its tasks, pair problems, and conformance vectors |
<!-- END GENERATED: contract table -->

`bob <command> --help` is the concise usage source for that command, and
these guides follow it. The one-line labels in `bob --help` are a short
index.
