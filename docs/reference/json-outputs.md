---
title: JSON outputs
description: Machine-readable Bob output contracts.
---

# JSON outputs

Examples: `BOB_NOW=2026-10-20T12:00:00` and `TZ=UTC`.

## Framing

Read stdout and check the exit status. Usage errors exit 2.
Responses can include warnings or errors. Others go to stderr.
[Reference import previews](../highlights-create.md#dry-run-output)
can print human-readable text even with `-j`.
Some errors are unversioned: `{"ok":false,"error":"…"}`.

`…` marks omitted fields.

```bash
bob capture-parse -f json -- 'Buy milk @dev'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"input":"Buy milk @dev","body":"Buy milk","mode":"task","route":"dev","section":null,"block_id":null,"needs":[],"spans":[{"start":9,"end":13,"kind":"route"}],"diagnostics":[]}
```

```bash
bob plan -f json -b /path/to/synthetic-vault
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":3,"date":"2026-10-20","daily_file":"2026/20261020.md","status":"ok","caps":{"max_links":…,"max_next":…,"max_pending":…,"max_ready":…,"max_review":…},"today":{"count":0},"today_tasks":[],"today_roots":[],"links":{"count":0,"cap":…,"over":false,"off_clock":0},"next":{"count":0,"cap":…,"over":false},"pending":{"count":0,"cap":…,"over":false},"review":{"count":0,"cap":…,"over":false},"theme_names":[],"entries":[],"warnings":[]}
```

The sum of `today_roots[].tasks` equals `today.count`. `@unfiled` has a null hue.

## Capture and protocol helpers

[Capture JSON](json-capture.md#capture-and-protocol-helpers) covers
[`machine` and `machine_pick`](json-capture.md#sase-block-recipes),
[tags](json-capture.md#task-tags), [recurring closes](json-capture.md#recurring-closes),
[past work](json-capture.md#took-receipts), [successor offers](json-capture.md#session-edits-and-successor-offers),
[album](json-capture.md#album-reports), [record](json-capture.md#record-reports),
[area](json-capture.md#area-reports), [notebook](json-capture.md#notebook-reports),
[project](json-capture.md#project-reports), [task log](json-capture.md#task-log-reports)
and [bank](json-capture.md#bank-reports) reports.

## Plan, readiness, freshness, and stats

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob plan` | `-f json` | Date, status, caps, Today tasks and root counts, `next`, `review`, `pending`, `snoozed` forecast, `daily_refs` with `day_timezone`, and `warnings` | `schema_version: 3` | [Plan](../plan.md#snoozed-forecast), [Daily references](../plan.md#daily-references) |
| `bob ready` | `-f json` | `notes[]` with Ready counts and caps, `totals`, `warnings` | `schema_version: 1` | [Ready cap per note](../plan.md#ready-cap-per-note) |
| `bob ready NOTE` | `-f json` | One `note`, counted Ready `tasks[]` in line order (excludes recurring tasks and `^prj`), and `also` with counts for `next`, `review`, `pending`, `blocked` and `recurring` | `schema_version: 1` | [Ready worklist](../plan.md#ready-cap-per-note) |
| `bob freshness` and `bob freshness list` | `-f json` | Review queue (`config` stages/limits; per-row `base_tier`/`mail`/`agent`/`keeps`/`decide`/`stage`/`stage_rank`/`stage_total`) | `schema_version: 19` | [Freshness](../freshness.md) |
| `bob freshness seed` | `-f json` | Seed dry-run: stamped counts, buckets, skipped | `schema_version: 19` | [Freshness](../freshness.md) |
| `bob gaps list` | `-f json` | `day_span`, `gaps[]`, `stale_empty` | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps check` | `-f json` | `days[]` findings, `empty` counts | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps note` | `-f json` | `date`, `note`; moves add `moved_from` | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps offer` | `-f json` | `threshold_minutes`, `offer` | `schema_version: 1` | [Gap Notes](../gap-notes.md#offer-rule) |
| `bob gaps sync` | `-f json` | `dry_run`, `days[]` | `schema_version: 1` | [Gap Notes](../gap-notes.md#empty-gap-bullets) |
| `bob walks` | `-f json` | `walks[]` is `s`/`w`/`b` attention (`available`, `attention`, `tier`, `label`; family extras); top-level `today_walk` is `t`, with `counts.links`/`cap`/`excess`, and `agent_walk` is `a`, with `counts.tasks`/`needs_you`/`failed`/`review`; `gmail_tasks` is the Gmail envelope: `news` and `due`, each null or `count`/`label`/`lines` | `schema_version: 1` | [Walk attention](../walks.md) |
| `bob stats overview` | `-f json` | Glance plus `gap_time`, including phrase totals in `by_note` | `schema_version: 1` | [Stats](../stats.md) |
| `bob stats show` | `-f json` | Metric details, `day_spans`, `numbers` | `schema_version: 1` | [Stats](../stats.md), [Gap Time](../gap-time.md) |
| `bob stats collect` | `-f json` | `days[]`, `sources[]`, `blank` | `schema_version: 1` | [Daily tallies](../stats.md#daily-tallies) |
| `bob stats metrics` | `-f json` | Catalog with `gaps`/`coverage`, `collected_from` | `schema_version: 1` | [Stats](../stats.md) |

**Counting In Progress tasks.** [Review](../plan.md#the-review-lane) counts
visible `[/]` tasks whose own line links an agent waiting for you.
Pending counts the rest. To count both, add `review.count` and
`pending.count` (`bob plan`), or `also.review` and `also.pending`
(`bob ready NOTE`). If the agent configuration cannot load, both review
fields are `null`; use Pending alone.
The [agent walk](../walks.md#a-agents) can hold other checkboxes.

**Due tasks.** In `bob freshness`, `queue[].tier` selects the review
group. Answers follow `base_tier`, but `decide` is `false` on `pending`
rows whose agent waits. For `base_tier: "pending"`, the first match wins.

| Condition | `tier` | Extra information |
| --- | --- | --- |
| [Newer email reply](../freshness.md#4-evaluation) | `gmail` | `mail.note` identifies the saved thread |
| Agent waiting for you | `in_review` | `agent`: `note`, `name`, `group`, `since` |
| Reading task (`#ref`, `^ref`) | `ref` | None |
| Otherwise | `pending` | None |

Other reading tasks outside GMAIL use `ref`.
`agent` is null outside REVIEW, `mail` outside GMAIL. Each `counts.*_due`
covers one group.
In [`bob walks`](../walks.md#a-agents), `in_review` belongs to the morning
walk (`s`), and `agent_walk.counts.review` to the agent walk (`a`).

## Period notes

Period JSON uses `schema_version: 1`; brief successes use `3` and
`brief_version: "brief v3"` (error envelopes keep `schema_version:
1`). Day briefs carry the `day v1` instruction object; period briefs
the matching `weekly v3` kind. `show`, `brief`, and `draft`
accept `yesterday`, `last-day`, `last-week`, `last-quarter`,
`last-year`, and other day/period subject forms.

| Command | Flag | Shape | Contract |
| --- | --- | --- | --- |
| `bob periods` and `bob periods list` | `-f json` | `rows[]` with identity, path, review state, Summary; `-p` adds `problems[]` | [CLI](../periods.md#cli-so-far) |
| `bob periods ensure` | `-f json` | `created`, `filled`, `existing`, `dry_run`; `-R` reports `refreshed`, `skipped_reflected`, `up_to_date`, commit | [CLI](../periods.md#cli-so-far) |
| `bob periods show` | `-f json` | Days: `subject`, `intentions`, `summary`, `summary_state`, `reflection`, `review_state`, warnings. Periods: note metadata, navigation, six facts (Gaps: pooled coverage), `numbers`, lanes, `charts.when`, columns, groups, children, catalogs, warnings | [Reports](../periods.md#period-reports), [Daily subjects](../periods.md#daily-subjects-and-guarded-field-updates) |
| `bob periods brief` | `-f json` (default Markdown) | Instructions, header, intentions, facts (Gap Time, ranked day gaps, numbers), time, period parts, grouped completions, open work, Bryan's words, prior-day summary, events, v3 neighbours, week day summaries with coverage, off-clock, caveats | [Agent briefs](../periods.md#agent-briefs-brief-v3) |
| `bob periods draft` | `-f json` | `id`, `words`, actual `review_state`, additive `summary_state`; refusals carry `error` | [Drafting reviews](../periods.md#drafting-reviews) |
| `bob periods update` | `-i FILE` (`-` for stdin), `-f json`; `-n` previews | Subject, dry-run/changed flags, before/after fields and fingerprints, inverse operations, warnings | [Guarded field updates](../periods.md#daily-subjects-and-guarded-field-updates) |
| `bob periods migrate` | `-f json` | Dry-run/write status, path changes, skipped navigation, sample diff, ISO years, commit | [Migration](../periods.md#migration) |

## Note properties

Both use `schema_version: 1` and `ok`. NOTE is an existing Markdown path:
vault-relative (optional `.md`) or absolute inside the vault.

| Command | Flag | Shape | Contract |
| --- | --- | --- | --- |
| `bob props show NOTE` | `-f json` | Path, note kind, `props_v1` plus the kind-specific `props_contract_v1` or `props_ref_contract_v1`, semantic fingerprint, frontmatter state, ordered properties with values, kinds, styles, ownership roles, diagnostics, settings `contract` | [Show report](../props.md#show-report), [Settings contract](../props.md#settings-contract), [Reference settings](../props.md#reference-settings) |
| `bob props update NOTE` | `-i FILE` (`-` for stdin), `-f json`; `-d` previews | Path, dry-run/changed flags, before/after fingerprints, inverse operations, frontmatter diff, warnings, `effects`, resulting properties, settings `contract` on area/project/reference notes | [Update envelope](../props.md#update-envelope-and-operations), [Settings contract](../props.md#settings-contract), [Reference settings](../props.md#reference-settings) |

`show` may succeed with damaged YAML. An update's `expect` is `show`'s
fingerprint. Stale fingerprints and owned-key edits are refused. Neither
commits or syncs.

## Task types and relation labels

`bob types`, `relations`, `tags` and `templates` default to `list`. `tags` reads
configuration only. `types` and `relations` may cache vault data. `describe`,
`hide`, `unhide` and `color` write preference journals. `templates add` captures
tasks. `rename`, `split` and `migrate` rewrite content in verified
transactions. `-d` or `-n` previews; `split -t` prints templates.

Task type fields include `themes`, `theme_refs`, `added_theme_refs` and `theme_hues`.

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob types list` | `-f json` | `today`, `window_days`, `counts`, `themes` (optional `lead`), hue `hints`, `renamed_reappeared`, `warnings`; no `ok` | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types hide`, `bob types unhide` | `-f json` | `ok`, `hidden` or `unhidden` names, and `via` | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types color` | `-f json` | `ok`, `name`, `hue`, `pinned`, and `via`; `auto` returns `hue: null` and `pinned: false` | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types migrate` | `-f json` | `fields`, `defaults`, `files` (`{path, fields, defaults}`), `needs_repair`, `conflicts`; writes add `mode`, `commit`, and `sync` | `schema_version: 1` | [Migrating theme spellings](../task-types.md#migrating-theme-spellings) |
| `bob types rename` | `-f json` | `mode`, `changed`, `from`, `to`, `merge`, affected `files` and `entries`, `state`, `color`, `commit`, `sync`, and `warnings` | `schema_version: 1` | [Global rename](../task-types.md#pt10-global-rename) |
| `bob types split` | `-f json` | template: `mode: "template"`, `theme`, `entries`; preview/write: `mode`, `theme`, `targets` (`new`, `exempt`), `kept`, `unmapped`, `remaining`, `files` with `{line, ref, before, after}`, `commit`, `sync`, and `warnings` | `schema_version: 1` | [Split by entry](../task-types.md#pt11-split-by-entry) |
| `bob tags list` | `-f json` | `source` (`builtin` or `config`), `tags`, `deprecated`, `bob_owned`, `warnings`; no `ok` | `schema_version: 1` | [Tags](../capture.md#tags) |
| `bob templates list`, `show`, `check`, `add` | `-f json` | Templates and tasks | `schema_version: 1` | [Task templates](../task-templates.md#json) |
| `bob relations list` | `-f json` | `ok`, `counts`, `labels` with spellings and replacements, `renamed_reappeared`, `warnings`. Optional row fields: `description`, `undescribed`, `cancels_source`, `completes_source`, `closes_after`, `merges_source`, `offers_source`, `holds_agent` and `moves_dependents`. `-a` includes hidden labels and unused effect labels (`configured: true`) | `schema_version: 1` | [Relation vocabulary](../task-relations.md#rv7-contracts), [label effects](configuration.md#relations) |
| `bob relations describe` | `-f json` | `ok`, `label`, `key`, `description`, `previous_description` when it replaced one, `via`, and `warnings`; errors: `invalid_label`, `invalid_description`, `reserved_label`, `unchanged`, `lock_busy`, `io` | `schema_version: 1` | [Describing a label](../task-relations.md#rv11-describing-a-label) |
| `bob relations hide`, `bob relations unhide` | `-f json` | `ok`, `hidden` or `unhidden` names, and `via` | `schema_version: 1` | [Relation vocabulary](../task-relations.md#rv7-contracts) |
| `bob attachments import` | `-f json` | `attachments` (`{source, display, saved, kind (image\|video\|file), reused, embed, size_bytes, sha256}`), `warnings` (`string[]`); errors: `missing`, `not_a_file`, `not_absolute`, `too_many`, `too_large`, `not_synced`, `lock_busy`, `io` | `schema_version: 1` | [Attachment origins](../attachments.md#bob-attachments) |
| `bob attachments origin` | `-f json` | `path`, `origin` (`{source, display, host, ts, via, state}`) or `null`, and `warnings` | `schema_version: 1` | [Attachment origins](../attachments.md#resolution) |
| `bob relations rename` | `-f json` | Rename plan: affected files/lines, counts, preferences, `description_note`, `needs_description`, inverse labels, commit/sync, warnings. `-r` adds `reversed`, relation `moves[]`, and `minted_block_ids[]`; task lines are one-based | `schema_version: 1` | [Rename transaction](../task-relations.md#rv8-the-rename-transaction), [Reversing a label](../task-relations.md#rv10-reversing-a-label) |
| `bob task relate` | `-f json` | Relation changes, optional [`close_after`](json-capture.md#relation-labels) and [`agent_starts[]`](../task-relations.md#agent-starts), pull-in, lifecycle results, errors, additive `planned_paths`/`write_images` (`{path, before_sha256, after_sha256}`, lowercase SHA-256, `null` if missing) | `schema_version: 1` | [Task relate](../task-relations.md#md9-bob-task-relate) |

`bob relations list` includes `close_after_labels` when nonzero.
See [close-after preview fields](json-capture.md#relation-labels).

A [missing required description](../task-relations.md#rv11-describing-a-label)
aborts even dry runs with `relation_label_undescribed`.
`bob task relate` exits 1 (`error.code`, `error.details.label`).
[`bob capture`](json-capture.md#relation-labels) exits 2 (`code`, `label`).

## Tasks, reconciliation, and queries

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob task move` | `-f json` | Move plan and repaired-link report | `schema_version: 1` | [Task move](../task-move.md) |
| `bob task restore` | `-f json` | Same move report for an archive source: `moves[]` carries the bound or `-d` destination, `status_symbol` reflects `--reopen`, commit subject is `bob task restore …`; `agent_todo` when a reopened request has [TODOs to confirm](../task-todos.md#confirm) | `schema_version: 1` | [Task archive](../task-archive.md#restore) |
| `bob task archive` | `-f json` | Moves, holds, skips, link repairs, renames, diagnostics, Git and exit results; `-n` previews | `schema_version: 2` | [Task archive](../task-archive.md#json) |
| `bob task close-after` | `-f json` | `tasks[]`, `closed[]`, `held[]`, `waiting[]`, `message`, optional dry-run `accept_message`, `planned_paths`, `write_images`, `applied`, `warnings`, sync and commit results, `error` | `schema_version: 1` | [Close-after results](../task-relations.md#close-after-command) |
| `bob task merge` | `-f json` | `merges[]` with locations, outcome and repairs, `summary`, `planned_paths`, `write_images`, `pull_in`, write paths, Git results and error | `schema_version: 1` | [Task merge](../task-merge.md#9-command-line) |
| `bob task rename-drawer` | `-f json` | Rename plan (`OLD NEW`) for whole-bold task drawers and eligible project sections | `schema_version: 1` | [Renaming drawers](../task-requirements.md#35-renaming-drawers) |
| `bob task split` | `-f json` | `candidates[]`, `splits[]` with owner, new tasks, stubs, placement, cursor, notice, and clamped counts; `renamed_block_ids[]`; write paths, Git results, and error; `agent_todo` when a new request has [TODOs to confirm](../task-todos.md#confirm) | `schema_version: 1` | [Task split](../task-split.md#3-command-line) |
| `bob task tidy` | `-f json` | Routes, `settle`, `settling` paths, counts (`notes_settling`/`minutes_repaired`), per-file before/after plus `stale_fields`, commit, sync, warnings, I/O errors, error | `schema_version: 1` | [Tidying task blocks](../task-requirements.md#34-tidying-task-blocks) |
| `bob task reconcile` (aliases `task-status-hooks`, `mark-next-tasks`) | `-f json` | Lanes, `sorted_pomodoros`/`gap_notes_moved`/`gap_bullets_added`/`gap_bullets_pruned`, `grouped_task_sections` with [split-lane counts](../task-status-hooks.md#one-section-or-three) | Unversioned | [Task Status Hooks](../task-status-hooks.md) |
| `bob task reroll` (alias `randomize`) | `-f json` | Re-roll plan and per-task outcomes | `schema_version: 1` | [Randomize](../randomize.md) |
| `bob questions list` | `-f json` | `enabled`, `count`, `answered`, `questions[]`, `warnings[]`; `-t` returns one full `question` | `schema_version: 1` | [Question tasks](../questions.md#json) |
| `bob questions answer` | `-f json` | `changed`, `action` (`answered`, `replaced`, or `unchanged`), and `question` | `schema_version: 1` | [Question tasks](../questions.md#json) |
| `bob questions decline` | `-f json` | `dry_run`, `changed`, `action`, `question`, `note_edit` | `schema_version: 1` | [Declining](../questions.md#declining) |
| `bob questions file` | `-f json` | `dry_run`, `question`, `form`, `guard`. Check `form.missing[]` and `form.root` (or null). A write adds `changed` and `action` (`filed`, `updated`, or `unchanged`). `-l` adds `note_edit` | `schema_version: 1` | [The form](../questions.md#form) |
| `bob questions check` | `-f json` | `enabled`, `count`, `problems[]` with `code`, `fix`, and `decline`, `warnings[]`; exits 1 on problems | `schema_version: 1` | [Checking questions](../questions.md#check) |
| `bob ideas` | `-f json` | By subcommand | `schema_version: 1` | [Idea notes](../idea-notes.md#json) |
| `bob query` | `-f json` (default is `paths`) | `engine`, `query_kind`, `format`, `paths`, `result`, and `warnings` | Unversioned | [Bob query](../dataview.md) |
| `bob snooze` (`list`, `add`, `drop`, `wake`) | `-f json` | Queue rows (including `wake_notice_eligible`), add/drop results, and wake batches; deferred writes keep verb keys; list includes `wake_notice_version: 1` and canonical `vault_root`; wake receipts record the notification channel and vault identity | `schema_version: 1` | [Snoozed tasks](../snooze.md#cli) |
| `bob prose format`, `adopt`, `list`, `outline` | `-f json` | `prose_diff_v1`, `prose_snapshots_v1`, `prose_snapshot_write_v1`; format history; list omits `edits` | `schema_version: 1` | [Prose JSON](../prose.md#json-articleplan-v1) |
| `bob prose cues` | `-f json` | `albums[].prose` alone; `-s` narrows | Unversioned | [The `prose` object](../records.md#the-prose-object) |
| `bob prose snapshot`, `snapshots`, `diff` | `-f json` | Versions and reading-copy outcomes; `--print` verified bytes; `--snapshot` retries; `--recover` exact matches; word-level `prose_diff_v1` | `schema_version: 1` | [Prose snapshots](../prose.md#snapshots) |
| `bob prose extract`, `inline`, `align` | `-f json` | ProseConversion (optional `summary`) or [align plan](../records.md#aligning-sections-with-headings); preview unless `-w` | `schema_version: 1` | [ProseConversion](../prose.md#json-proseconversion-v1) |

`bob articles` aliases `bob prose`. `bob nightly` has no JSON flag.

**Merge locations.** `bob task merge` uses one-based lines. `source.line`
identifies the original task. [Sources without IDs](../task-merge.md#no-id) use
`source.key` instead of `source.block_id`. Optional `target.line`, `landing.line`
(new bullet) and `retired.line` (cancelled source) use the final layout.
Previews list `planned_paths` in write order and leave `applied_paths` empty.

**Reconciliation.** `grouped_task_sections[]` lists changed sections only.
`next_and_in_progress` counts `[*]` and `[/]` tasks. Split sections break
that total into `review`, `in_progress` and `next`. These are also
`moved_blocks[].destination` values. Joined sections use null counts for
all three and one destination, `next_and_in_progress`.

## Note snapshots

[`bob snapshots`](cli/snapshots.md) defaults to `list`. JSON reports use
`-f json`, `schema_version: 1`, and a `command` such as `snapshots.keep`.
[`show`](../snapshots.md#show) prints the original bytes and has no JSON flag.

| Command | Result |
| --- | --- |
| `bob snapshots list [NOTE]` | `subjects[]` with versions, reading copies, and live changes. A named note adds `note` and `target`. A track and its album share a history. |
| `bob snapshots keep NOTE` | `written`, `version`, `reading`, `sync`, `warnings`, and `error`. `-m` skips the PDF. `-s VERSION` prints from kept text. |
| `bob snapshots diff NOTE [FROM] [TO]` | `from`, `to`, `changed`, and `engine` with [kind-specific results](../snapshots.md#snapshot_diff_v1). Defaults to the latest version against the live note. |
| `bob snapshots check` | `ok` and `findings[]`. Findings give exit 1. |
| `bob snapshots recover NOTE` | `recover.matched[]` and `recover.unmatched[]` for [exact matches in vault Git](../snapshots.md#recovering-old-reading-copies), plus `written`, `sync`, `warnings`, and `error`. |

Both `keep` and `recover` preview unless passed `-w`. If printing fails
after `keep -w` saves the text, the command exits 1. Check `version` and
`reading` separately. The [version ID](../snapshots.md#history)
is stable across syncs. A `vN` number can change when an earlier version
arrives. See [snapshot JSON](../snapshots.md#json) and [exit codes](../snapshots.md#exit-codes).

## Agent notes and requests

[`bob agents`](../agents.md#json) defaults to `list`. All subcommands
accept `-f json`, return `ok`, and use `schema_version: 1` except
`bob agents requests` (schema 3, or 4 while
[`relations.agent_wait_labels`](configuration.md#relations) is set, adding
[`waits_for[]`](../agents.md#waiting-requests) to every request; successes
include top-level `agent_wait_labels[]`).

| Command | Result |
| --- | --- |
| `bob agents requests` | Open `#agent` (or retired `#agent_plan`/`#agent_research`) tasks in `requests[]`, plus `warnings[]`. `-s` adds untagged tasks owning `sase` blocks (null `mode`). `mode` reports retired spellings even beside `#agent`. Rows carry [`machine`](../agents.md#writer-pin) (optional `auto`), `sase_block`, [TODOs](../task-todos.md#json) (`todo_count`, `todos[]`), and `question` ([answer state](../questions.md#requests), or null). `count` includes Blocked; `eligible` excludes it. |
| `bob agents requests -t LOCATOR` or `-n PATH -l N` | One `request` and `warnings[]`. [Targeted lookups](../agents.md#requests) accept untagged or closed tasks (closed has `todo_count` 0). `-t` also reads `done/` (`archived: true`, `eligible: false`). `PATH` is vault-relative; lines are 1-based. |
| `bob agents requests -t LOCATOR -f json -m` | One `request`, `warnings[]`, and linked emails in [`mail[]`](#agent-request-mail). |
| `bob agents requests -t LOCATOR -f json -a N -e DIGEST` | One `request`, bounded `attachment`, and `warnings[]` (same schema on errors). |
| `bob agents requests -t LOCATOR -f json -i N -e DIGEST` | One `request`, bounded `image`, and `warnings[]` (same schema on errors). |
| `bob agents relink` | `changed`, `path`, `skipped[]`, and `warnings[]`; rewrites evidence suffixes only. |
| `bob agents list`, `show` | `agents[]` or one `agent_note` with `owner`, `owned` (`host` stays the hostname), evidence, timeline, `progress`, `report_artifact`, `gate_id`, `task_block_changed`, `task_changes_*`, `for_bead*`, `recipe`, `log*`, `agent_count`; `show` has [`saved_recipe`](../agents.md#saved-block) and [`contributions[]`](../agents.md#contributions-json). |
| `bob agents anchor`, `place`, `refuse` | `changed`, locator, path, line, digests. `anchor` adds note revision, `refuse` also action and row, `place` [`machine_pick`](../agents.md#place). |
| `bob agents bind`, `update` | `changed` and `agent_note`. Bind reports task link and lane; update reports state, `stale_run`, `events_added`, and link-policy `warnings[]`. |
| `bob agents capacity` | `now`, ordered [`machines[]`](../agents.md#capacity-json), optional [`auto`](../agents.md#capacity-pacing); `-d` gives [one day](../agents.md#capacity-day). |
| `bob agents today` | [Picked-up tasks](../agents.md#today-json) |
| `bob agents accept`, `drop`, `redo` | Human-only actions return `changed`, `state`, and `agent_note`. `accept` adds `task_changed`, and `task_left_open: "gmail"` only when it leaves a [Gmail Task](../agents.md#accept-email) open. `redo` adds `change_request`. |

Requests have boolean `eligible`. `snapshot.reqs[].created_at`
requires a valid creation minute. Area and project entries in
`parent_chain[]` include
[`agent_instructions`](../agents.md#agent-instructions)
(`{state, items[], diagnostics[]}`) when set. `logged_runs[]` lists
[logged runs](../agents.md#request-logged-runs).

`queued: true` marks [pending writes](../agents.md#queued) on
requests or at top level for `anchor`, `bind`, `place` and `refuse`. Manual bindings
are never queued.
[Version 2 claims](../vault-git-sync.md#queue-records) preserve later edits
to the same eligible task. Version 1 may hold changed requests for review.

The [sync marker](../vault-git-sync.md#agent-task-marker) signals incoming edits.
In `agent_note`, [`task_changes_state`](../agents.md#task-changes) is `sent`, `read`,
`blocked`, `missed` or null, and [`for_bead_state`](../agents.md#for-bead) is
`working`, `closed`, `closed_elsewhere`, `open` or null.
`evidence_items[]` holds text. `evidence_links[]` gives
`{index, status, url, label, project}` for Bob-rendered suffixes,
indexed from zero.

### Agent request snapshots

Schemas 2+ add five fields to each [request snapshot](../agents.md#requests).
The original `title`, `reqs`, `notes`, and `images` keep formats and ordering.

- `title_parts` holds the task title as inline parts.
- `rows` holds authored content in document order. Each row has an `id`
  (`r1`, `r2`, …), a `parent` (earlier row ID or null for a direct child),
  a `depth` starting at 1, and a `role`. All roles except `code` carry `parts`.
- `attachments` lists distinct embed targets in order of first appearance,
  starting with the title. Wiki and Markdown embeds share one sequence.
- `metadata` contains `tags` in authored order, including the leading `#`,
  and optional `type`, `priority`, `created`, `scheduled`, `start`, and `due`
  field values. The task filter, agent request tags, and Bob-owned tags
  such as `#prj_is_blocked` and `#awaiting_reply` are excluded.
- `relations` lists managed link lines in source order, excluding Moved and
  Sub-projects. Each has ordered `targets`, a `kind`, and an `origin` of
  `authored` (`depends-on`, `links`) or `generated` (`blocks`, `linked-from`).

| Row role | Additional fields |
| --- | --- |
| `req` | `req_n` matches `reqs[].n`. The row carries the same `path`, `state` (`pending`, `met`, `moot`, `dropped`, `carried`, or `excluded`), and optional `created_at`. |
| `note` | Optional `stamp` and `signer` from the note lead. |
| `drawer` | `name` in its original spelling. |
| `checklist` | Boolean `checked`. |
| `code` | Fence `info` and literal `text` without the surrounding fence or container indentation. |
| `continuation` | The non-list line's `parts`. |
| `subtask` | `title`, `locator`, and `lane`. The stub omits the subtask's children. |

Rows exclude managed links, mail wires, logs, [warnings](../task-anatomy.md#warnings),
the direct SASE fence, their descendants, and [filed refusals](../agents.md#refuse).
`notes[]` also excludes warnings and filed refusals. Inline parts omit tags,
fields, trailing block IDs, and agent links but preserve inline code literally.

| Part `t` | Fields |
| --- | --- |
| `text` | `text` including spacing between parts. |
| `link` | `display` (alias, link text, or note stem) and a local `target`. |
| `url` | `url` including the scheme and `display` (empty for bare URLs and autolinks). |
| `embed` | One-based `attachment` matching `attachments[].n`. Plain links to capture clips in `file/` count as embeds. |

Inline `target` and `relations[].targets[]` share these local facts.
Relation targets also carry `display` (alias or note stem) directly.

- `kind` (`task`, `note`, `missing`, or `ambiguous`), `chain_stems` starting
  with the linked note, `agent_stems`, and `mail` (true for the mail folder
  or a saved email anywhere).
- Resolved notes add vault-relative `path` and `stem`. Fragments add
  `fragment_kind` (`heading` or `block`). Tasks add `locator`, `title`, and
  `lane`, with `agent_stems` from that task line's agent links.
- Only archive matches add `archived: true`. Bob tries `done/` after live notes.
- An agent report's note or reading task adds `report` with the note's
  `title`, `captured`, `agent`, and saved `repo` (Git `remote`, repository-relative
  `path`, `commit`). Missing fields, local source paths, and highlights stay out.
  Missing, damaged, or oversized records silently omit `repo`.

Parsed `links` and `linked-from` targets also include these keys when applicable.

| Key | Value |
| --- | --- |
| `label` | The [relation label](../task-relations.md) as the line spells it. On `linked-from` it is the other task's label, read from that task's side. |
| `label_description` | The label's one sentence, when it has one. “It” is the task that holds the link. |
| `default_label` | `true` for the `label` Bob itself [gives new agent reports](../highlights-create.md#relate-to). |
| `mention` | `true` for a generated `💬 mentions` entry, which never has a `label`. |

Each attachment has `n`, `kind`, lowercase `ext`, `status`, and `owners`
(distinct `title` or row IDs in source order). Local files can also supply
`path` and `size_bytes`. Images, video, audio, PDFs, and Markdown or text
clips have kinds `image`, `video`, `audio`, `pdf`, and `text`. Their status is
`resolved`, `missing`, `ambiguous`, or `too_large` (over 16 MiB). Embedded
notes outside the clip folder are `transclusion`. Other file types are
`file`. Both report `unsupported`. Remote embeds report `remote` for both
kind and status. Discovery returns no attachment bytes.

For a [guarded file read](../agents.md#guarded-task-image-reads),
`--attachment-index` selects a resolved attachment by `n` and adds
`attachment` beside `request`. The mutually exclusive `--image-index`
indexes `images` only and adds `image`. Both objects contain `index`,
`note` (the task's residence), `size` in bytes, lowercase hex `sha256`,
standard `base64`, and `positions[]`. Only `attachment` adds `kind` and `ext`.

Each occurrence has a source `line`, `owner_kind`, `owner_position` within
that kind, and `embed_position` within that owner, all numbers starting at 1.
The owner kinds are `title`, `requirement`, `note`, and `checklist`.
Attachment reads also support `drawer`, `continuation`, and `subtask` and
count all embed parts in source order, including repeated references.

| Attachment error code | Reason |
| --- | --- |
| `attachment_index_invalid` | The index is zero or past the end of `attachments`. |
| `attachment_not_found` | The target is missing, ambiguous, unsafe, or not a regular file. |
| `attachment_unsupported` | A remote embed, note transclusion, or unsupported file type. |
| `attachment_too_large` | The file exceeds 16 MiB. |
| `attachment_changed` | The file or its resolution changed during the read. |

These refusals exit 2. Both indexes require the configured writer
(`not_writer`) and the current task block digest (`invalid_digest` for bad
syntax, `digest_mismatch` with exit 3 for a stale digest).

### Agent request mail

With `--mail`, a targeted request adds `mail[]` beside `request`, one entry per
email the task [links](../agents.md#email-reads). Every entry has the same keys:

| Key | Value |
| --- | --- |
| `path` | Vault-relative path of the mail note. A link that leads to no single note keeps its target as written. |
| `title`, `sender` | The thread's subject, and who sent its first message. |
| `thread_id` | The Gmail thread ID. |
| `updated` | When the thread's last saved message was sent, as an RFC 3339 time. |
| `text` | The note below its frontmatter: the title, your notes, and every saved message. |
| `error` | Null, or `{code, message}` when the email could not be read. |

A key the note does not have is null. An entry with an `error` has only `path`
besides it. Its `code` is `mail_note_missing`, `mail_note_ambiguous` (several
notes share the name), `mail_note_unreadable`, or `mail_note_invalid` (not a
saved email, or damaged frontmatter).

## References, jobs, Keep, plugins, and status

`ref find/list/show` rows contain `book: null` or a [book](../books.md#json)
summary `{project, chapters: {total, read, skipped, current}}`.
Only `show` adds nonempty `chapters.rows`.
The [reference row](../ref.md#json-envelope) also carries `agent` and
`agent_url` for the agent credited with producing the report. Each can
be null. The hosted agent page is separate from the source URL.

While a [reading task is queued](../highlights-ref-sync.md#queued-reading-tasks),
`task.queued` is `true`. `task.path` and `task.link` identify the intended destination.
Bob omits `task.queued` once the task is in the note. This flag is independent of
the reference's reading state.

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob audible search` | `--json` / `-j` | Ranked hits plus `filed_stem`; empty `[]` exits 1 | Unversioned | [Audible](../highlights-create.md#audible) |
| `bob ref create` | `-d -j` (dry run only) | Output can include human text or consist entirely of it. JSON plans contain `ok`, `dry_run`, `writes: "none"`, and optional `agent`, `agent_url`, and `relate_to`. Book plans can include `outline`, `book_birth`, or `book_overwrite`. | Unversioned | [Output by source](../highlights-create.md#dry-run-output), [credits and recapture](../highlights-create.md#recapture), [`relate_to`](../highlights-create.md#relate-to) |
| `bob ref find` | `-f json` | Library verdicts and title candidates | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref list` | `-f json` | Reading state, dates, parents, nullable `source_markdown` | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref show` | `-f json` | Note, annotation pointers, nullable `source_markdown`, nonempty `sections` | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref code` | `-f json` | One reference's saved source and render-time code catalog, optional block/page filters, and a status (`available`, `no_code`, `no_catalog`, `no_source`, `source_missing`, `source_invalid`) | `schema_version: 1` | [Reference library](../ref.md#bob-ref-code) |
| `bob ref links` | `-f json` | One reference's recorded URI links with bob-computed `label`, `site`, and `markdown`, optional link/page filters, and a status (`available`, `no_links`, `not_recorded`, `no_catalog`, `no_source`, `source_missing`, `source_invalid`) | `schema_version: 1` | [Reference library](../ref.md#bob-ref-links) |
| `bob ref scan` | `-f json` | Scan mode, write and intake state, summaries, failures, queued, held, and parent_reverts; intake-only queues PDFs/audio without annotation. Hard failures use an error envelope. | `schema_version: 1` | [JSON output](../highlights-ref-sync.md#json-output) |
| `bob ref today` | `-f json`; `-d` previews | Links the reading task or current book chapter. `mode`: `dry_run`/`write`; `changed`, `ref`, `task`, `pomodoros`, `capture` | `schema_version: 1` | [bob ref today](../ref.md#bob-ref-today) |
| `bob ref reparent` | `-f json`; `-d` previews | `mode`: `dry_run`/`offline`/`live`; `references`, `changed`, `applied`, `committed`, commit/sync, applied/deferred paths, recovery | `schema_version: 1` | [Reparent](../ref.md#moving-a-reference) |
| `bob ref rename` | `-f json` | Rename plan and rewritten-link report | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref meet` | `-f json` | List or filing/queued receipt with unique keys and typed errors | `schema_version: 1` | [Meeting notes](../meeting-notes.md) |
| `bob ref migrate-tasks` | `-f json` | Migration plan for open ref tasks | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref migrate-zorg` | `-f json` | Zorg-record migration plan | `schema_version: 1` | [Reference library](../ref.md) |
| `bob ref jobs list` | `-f json` | Queued background jobs plus a `summary` | `schema_version: 1` | [Ref jobs](../ref-jobs.md) |
| `bob ref jobs run` | Human only | Clips pending jobs through the shared ingest | No JSON flag | [Ref jobs](../ref-jobs.md) |
| `bob gcal calendars` | `-f json` (default is `table`) | Calendar identity rows with optional `mark` | `schema_version: 1` | [Bob Gcal](../gcal.md) |
| `bob gcal` and `bob gcal list` | `-f json` (default is `table`); `-a` adds omitted events | Local-day events with identity, RSVP, note summary, directives, clock, buffer, warnings, vault state, and last sync; titles stay bare | `schema_version: 1`, `day`, `calendars`, `events`, `counts`, `last_sync`, `past_open`, `warnings`, `deprecations` | [Bob Gcal](../gcal.md), [Private event notes](../gcal-notes.md) |
| `bob gcal doctor` | `-f json` | Checks (`id`, `status`, `summary`, `fix`); calendar summary names the sync set and marks non-primary names | `schema_version: 1` | [Bob Gcal](../gcal.md) |
| `bob gcal sync` | `-f json` (default is `human`); `-d` previews; `-q` silences success chatter | One-day Events/MEET report: row actions, identities, buffers, notes, waiting/held outcomes, warnings, and sync stamp | `schema_version: 1` | [Bob Gcal](../gcal.md#sync), [Private event notes](../gcal-notes.md) |
| `bob gcal note` | `-f json` (default is `human`); `-l`, `-a`, `-D`, `-i`/`-C`, `-s` | 90-day event selection, note summaries, landing state, candidates, and orphans. Listings omit note text and organizer email; show includes note text | `schema_version: 1` | [Private event notes](../gcal-notes.md) |
| `bob gcal login` | `-f json` | One-time setup report: `already_connected`, `account`, `client`, calendar counts, `sign_in` (`already_connected`, `browser`, `paste`), `client_source` (`stored`, `file`, `gog_client`, `downloads`, `pasted`), `client_project`, `reconnected` | `schema_version: 1` | [Bob Gcal](../gcal.md) |
| `bob gcal logout` | `-f json` | Removed grant: `account`, `client`, `revoke_url` | `schema_version: 1` | [Bob Gcal](../gcal.md) |
| `bob gkeep` and `bob gkeep list` | `-f json` (default is `table`) | Keep inbox notes with counts, tag routes, and error hints | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep doctor` | `-f json` | Adapter and credential diagnosis | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep migrate-markers` | `-f json` | Marker-removal plan | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep migrate-tasks` | `-f json` | Link-repair plan for open tasks | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep pull` | `-f json` | `target` is the configured inbox. Each entry in `notes[]` reports `state`, `action`, `written` and `archive`. `destination` names the planned task note, even in a preview. It is null for `leave` and `archive_only`. For a task already handed off, see `handoff.destination`. `summary.agents` counts requests by state | `schema_version: 1` | [Keep JSON](../gkeep.md#json-output), [Notes for agents](../gkeep.md#notes-for-agents) |
| `bob gkeep status` | `-f json` | Cached pull count, check state, inbox count; `keep.indicator`: `show`, `tone`, `count`, `reason`, `label`, `lines` | `schema_version: 1` | [Keep indicator](../gkeep.md#keep-indicator) |
| `bob gkeep sync` | `-f json`; `-d` previews | Where each `##` note stands: `handed_over`, `queued`, `launched`, `refused`, `withdrawn`, `waiting`, `held`, `problem`, or `failed`, with its task, agent, or reason and the mark on its title; `skipped` when the run stopped early | `schema_version: 1` | [Keep sync](../gkeep.md#sync) |
| `bob gmail` and `bob gmail list` | `-f json` (default is `table`) | Saved threads with `turn`/`turn_since` and active body-free `archive_receipts[]` keyed by account/thread; `-a` is the complete offline snapshot. Unsafe receipts are null with `diagnostics[]`, `ok: false`; `-r` adds nullable `new_messages` and `remote_error` | `schema_version: 1` | [List](../gmail.md#list) |
| `bob gmail save` | `-f json` | `dry_run`, `results[]`, and `warnings`; each result includes identity, note, link, status, and message counts. Dry runs add per-result `preview`; a single result also exposes `note`, `link`, and any `preview` at the top level | `schema_version: 1` | [Save](../gmail.md#save) |
| `bob gmail search` | `-f json` (default is `table`) | `query`, `shown`, `limit`, and metadata-only `threads[]` with optional saved-note matches | `schema_version: 1` | [Search](../gmail.md#search) |
| `bob gmail peek` | `-f json` | Identity verdict, thread metadata, saved note, label, and message; no body or vault writes | `schema_version: 1` | [Peek](../gmail.md#peek) |
| `bob gmail link` | `-f json` | Link replacements | `schema_version: 1` | [Link](../gmail.md#link) |
| `bob gmail sync` | `-f json`; `-d` preview, `-c` digest, `-n` (`archive_skipped`) | Filing, watch, reopen, problem, and archive reports, summaries, warnings, receipts, and typed `failure_kinds`; gog exit 8/7 map to `transient`/`rate_limited` | `schema_version: 1` | [Sync](../gmail.md#sync), [Archive](../gmail.md#archive-on-close), [Watch](../gmail.md#watch), [Reopen](../gmail.md#reopen) |
| `bob gmail unarchive` | `-f json`; `-d` dry-run | Per-input results, frozen IDs, label, and errors | `schema_version: 1` | [Explicit undo](../gmail.md#explicit-undo) |
| `bob gmail attach` | `-f json` | Attachment import results | `schema_version: 1` | [Attachments](../gmail.md#attachments) |
| `bob gmail new`, `reply` | `-f json` | `status`, `note`, and `cursor: {line, column}` for the local edit | `schema_version: 1` | [Compose notes](../gmail.md#compose-notes) |
| `bob gmail draft`, `send` | `-f json` | Draft and `send -d`: `status: preview`, `preview`, and `digest` after storing a remote draft. Send: status and message identities. Send recovery runs first, including with `-d`, and can return without a preview | `schema_version: 1` | [Gmail drafts](../gmail.md#gmail-drafts), [Writing and sending](../gmail.md#writing-and-sending) |
| `bob gmail doctor`, `login`, `logout` | `-f json` | Setup checks, account, sign-in, and revocation results | `schema_version: 1` | [Bob Gmail](../gmail.md#json-output) |
| `bob plugins` and `bob plugins list` | `-f json` (default `table`) | Version, sync, vault state, optional deployment provenance; retired entries have `sync: "retired"`. Top-level `retired` count omitted when zero | Unversioned (`ok`, no `schema_version`) | [Bob Plugins](../plugins.md) |
| `bob plugins sync` | `-f json` | File outcomes, backups, optional deployment provenance, `not_configured` ids; optional `retired[]` reports folder and enablement removal outcomes | Unversioned (`ok`, no `schema_version`) | [Bob Plugins](../plugins.md#retirement) |
| `bob conflicts` and `bob conflicts list` | `-f json`; `-r` for `removed` | `counts`, `sync` (`{state, reason, runbook, last_attempt_at, last_success_at}`), `revision`, `undo`, `items[]`, `removed[]`, and `warnings`; errors: `vault_unusable`, `journal_unreadable`, `internal` | `schema_version: 1` | [Conflicts](../conflicts.md#json) |
| `bob conflicts resolve` and `bob conflicts undo` | `-f json`, with `-R` or `-r` | `dry_run`, `label`, `receipt`, `revision`, `answered[]` (`{id, title, path, choice, line}`), `files[]` (`{path, action, rows}`), and `remaining`; errors: `stale_note`, `not_open`, `choice_unavailable`, `overlapping_edit`, and [others](../conflicts.md#when-nothing-is-written) | `schema_version: 1` | [Conflicts](../conflicts.md#answer-json) |
| `bob vault-sync status` | `--json` / `-j` | Direct `StatusRecord`: attempt/success times, local/remote SHAs, commit/retry/duration counts, conflicts, interrupted-operation recovery, errors, clobbers, pending/recent task losses with restore hints, the last conflict reminder, `open_conflicts[]` (`{id, kind, path, title}`; null when the journal cannot be read), `note_queue` (enrollment, pending and held changes, last error, warnings; null when it cannot be read), and `agent_task_marker` (`{path, touched_at, enabled}`) | Unversioned (no `ok`, no `schema_version`) | [Vault Git sync](../vault-git-sync.md) |
| `bob tick` | `-f json`; `-d` preview, `-s` status | Host/vault/trigger/times, `exit_code`, ordered `steps[]`: outcomes (`ok`, `failed`, `waiting`, `skipped`), reasons, summaries, gates, history. Two-hour contention becomes `failed`/`stalled`; gate waits never escalate. Views add `mode`; plans add `would_run`. No top-level `ok`. | `schema_version: 1` | [Results and recovery](../tick.md#results-and-recovery) |
| `bob completion status` | `--json` / `-j` | Protocol, executable, and per-shell install state | `schema_version: 1`, `protocol: 1` | [Completion](../completion.md) |

## Other structured formats

These formats use their own flags.

| Format | Command and flag | Shape |
| --- | --- | --- |
| CSV | `bob stats overview -f csv`, `bob stats show -f csv` | The JSON report's rows |
| TSV | `bob ref migrate-tasks -f tsv` | Migration plan rows |
| Table | `bob plugins -f table`, `bob gkeep -f table`, `bob gcal calendars -f table` | Human tables; the default |
| Markdown | `bob query -f markdown`, `bob ref find -f markdown`, `bob ref list -f markdown`, `bob ref show -f markdown` | Rendered notes |
| Paths | `bob query` default (`-f paths`) | Newline-separated vault paths |

## Related

- [Your first Bob day](../start/first-bob-day.md)
- [Capture JSON outputs](json-capture.md) for capture and its helpers.
- [Capture syntax](capture-syntax.md) for the tokens these envelopes describe.
- [CLI reference](cli/index.md) for all flags.
- [Configuration and environment](configuration.md) for `BOB_*` names used above.
