---
title: JSON outputs
description: Machine-readable Bob output contracts.
---

# JSON outputs

Examples: `BOB_NOW`, `TZ=UTC`.

## Framing

JSON is stdout; chatter is stderr. Usage errors exit 2.
Some helper errors are unversioned
`{"ok":false,"error":"…"}`.

`…` marks omitted fields.

```bash
bob capture-parse -f json -- 'Buy milk @dev'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"input":"Buy milk @dev","body":"Buy milk","mode":"task","route":"dev","section":null,"block_id":null,"needs":[],"spans":[{"start":9,"end":13,"kind":"route"}],"diagnostics":[]}
```

```bash
bob plan -f json -b /path/to/synthetic-vault
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":3,"date":"2026-10-20","daily_file":"2026/20261020.md","status":"ok","caps":{"max_links":…,"max_next":…,"max_pending":…,"max_ready":…},"today":{"count":0},"today_tasks":[],"today_roots":[],"links":{"count":0,"cap":…,"over":false,"off_clock":0},"next":{"count":0,"cap":…,"over":false},"pending":{"count":0,"cap":…,"over":false},"theme_names":[],"entries":[],"warnings":[]}
```

`today_roots` sum to `today.count`; `hue` is null for `@unfiled`. See
[Plan](../plan.md#lints).


## Capture and protocol helpers

Parse/complete/rewrite never submit drafts. ID/name helpers can write; `-d` previews.
Template save/delete/clear mutate the shelf. Moving labels expose `moves_dependents`.


| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob clipboard` | `-f json` | Read-only selection and provider diagnostics; `would_succeed`, ages, or refusal `code` and message. Clipboard text is omitted | `schema_version: 1` | [Capture](../capture.md#clipboard) |
| `bob capture` | `-f json` | Item previews, block changes, `copy_text`, optional `clip_sha256` and `gap_note` | Unversioned (`ok`, no `schema_version`) | [Capture JSON](../capture.md#input-stdin-and-json-output), [Gap Notes](../gap-notes.md#capture), [capture snooze](#capture-snooze), [task requirements](../task-requirements.md#5-authoring), [Mail-close results](#mail-close-results) |
| `bob capture-parse` | `-f json` | Modes, spans, needs, diagnostics; `grammar: 50`. | `schema_version: 1` | [Capture parse](../capture.md#bob-capture-parse) |
| `bob capture-complete` | `-f json` | `grammar: 50`, contexts, candidates, ranges, effects; optional `route_scope` (`description`, `broader`, `legend`), `auto_apply`, and row `role`/`accelerator`/[`closed_at`](../task-instants.md#json); `-O` adds `omitted_closed_tasks` | `schema_version: 1` | [Capture completion](../capture.md#bob-capture-complete) |
| `bob capture-pomodoro-name` | `-f json` | Name write (or `-d` plan) for one open Pomodoro, plus optional `warnings` | `schema_version: 1` | [Capture](../capture.md) |
| `bob capture-pomodoros` | `-f json` | Ledger, warnings, `max_task_link_count`, optional `start_token`; `--tasks` adds agendas and `day_span`, including `start_now` during today's open gap | `schema_version: 1` | [Discovery](../capture.md#discovery-commands), [Gap Time](../gap-time.md), [Snoozed tasks](../snooze.md), [Pomodoro homes](../pomodoro-homes.md) |
| `bob capture-related` | `-f json` | Similar tasks or same-folder records, UTF-8 draft anchors, actions, already-linked tasks; `--query` ranks titles | `schema_version: 1` | [Capture](../capture.md#bob-capture-related) |
| `bob capture-rewrite` | `-f json` | `input`, `text`, `changed`, `cursor`, `rule` (including `expand_drawer_marker` and `expand_req_marker`), `edits`, optional `alias`; unchanged cursor requests add `sigil_alias_tip` | `schema_version: 1` | [Capture-rewrite contract](../capture.md#bob-capture-rewrite) |
| `bob capture-sections` | `-f json` | `route`, `count`, and non-`Tasks` `sections` | Unversioned (`ok`, no `schema_version`) | [Capture](../capture.md) |
| `bob capture-targets` | `-f json` | `bob_dir`, `count`, `targets` (`is_inbox` per row); notebook `kind: "notebook"`. Record rows: `kind: "record"`, `type` (album noun), optional `emoji`, `count`. Albums add `title`, `summary`/`owner`, `breadcrumb` | Unversioned (`ok`, no `schema_version`) | [Capture](../capture.md#record-notes) |
| `bob capture-task-id` | `-f json` | ID write (or `-d` plan) plus `note_path` and picker `*_replacement` strings; notebook notes add `item_kind: "note"` and `parent_replacement: "@nb+ID"` | `schema_version: 1` | [Capture](../capture.md) |
| `bob capture-drawers` | `-f json` | Whole-bold direct-child drawers plus catalog recents; rows include `marker` (`bold`) and project-note sections use `section` | `schema_version: 1` | [Task drawers](../task-drawers.md) |
| `bob capture-tasks` | `-f json` | Open tasks of one note with block IDs and status names | Unversioned (`ok`, no `schema_version`) | [Capture](../capture.md) |
| `bob capture-templates list` | `-f json` | Saved-template shelf entries | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates save` | `-f json` | Saved definition plus shelf position | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates show` | `-f json` | One saved definition | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates delete` | `-f json` | Removed entries plus remaining count | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates clear` | `-f json` | Cleared count | `schema_version: 1` | [Capture](../capture.md#saved-templates) |

New blocks expose `preview_rows[]` (`text`, `depth`, `role`): joining `text`
rebuilds bytes. Existing-block edits use `task_blocks`,
`pomodoro_blocks`, or `section_blocks`.
Clipboard sites appear in `clips[]` (`site`, `anchor`, `target`, `clip`);
`clip` aggregates them. A clipboard read adds `clip_sha256`.

`task_line` includes [note stamps](../capture.md#task-note-stamps); `text`
doesn't.

Only real Gap Note captures add `gap_note`
(`threshold_minutes`, `offer`, `written`, plus `moved` when non-empty);
both nullable keys stay. `moved[]` carries `from`, `at`, `text`,
`line`, `start`, `end`, `minutes`, and `open`. Line numbers reflect final
block ordering, including dry runs.
Body-free Gmail previews follow the [Gmail-link contract](../capture.md#gmail-links).

### Capture snooze {#capture-snooze}

`time` and `wake_at` resolve the same-day wake time; see the [full contract](../capture.md#capture-snooze).

### Record notes {#record-notes}

Examples use the [restaurant schema](../records.md#albums) with required
`status`, `category`, and `location`, plus an optional `visited: {values: date}`
field. Updates assume `eat/ninja_sushi.md` has `status: to_try`; section
completion assumes `eat.md` has a `# Ideas` heading.

```bash
bob capture-parse -f json -- 'Ramen Nagi @eat/'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"input":"Ramen Nagi @eat/","body":"Ramen Nagi","mode":"record_note","route":"eat","needs":["record_value"],"record":{"action":"create","type":"restaurant","label":"Restaurant","dir":"eat","path":"eat/ramen_nagi.md","stem":"ramen_nagi","stem_source":"title","title":"Ramen Nagi","missing":["status","category","location"],"notes":0,"assist_version":1,"fields":[{"key":"status","kind":"choices","required":true,"state":"missing"}]}}
```

Existing `@eat/ninja_sushi` is `record_update` (`stem_source: "existing"`). Fields
expose `value`/`display` and `before`/`before_display`; `missing` lists empty
required fields. Capture writes `kind: "record_update"`, `placement: "updated"`,
and `note_files[].action: "update"`.

```bash
bob capture -f json --dry-run -- "$(printf '%s\n' 'Ramen Nagi @eat/' '- status:: liked' '- category:: Ramen' '- location:: Clark')"
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"dry_run":true,"kind":"record_note","placement":"created","relative_target":"eat/ramen_nagi.md","record_note":{"action":"create","label":"Restaurant","emoji":"🍽️","path":"eat/ramen_nagi.md","notes":0,"properties":[{"key":"status","label":"Status","value":"liked","display":"💚 Liked","source":"typed"}]},"note_files":[{"path":"eat/ramen_nagi.md","action":"create","record_type":"restaurant","body":"","properties":[{"key":"status","label":"Status","value":"liked","display":"💚 Liked","source":"typed"}],"markdown":"---\n…\n\n[[eat|↑ Eat]]\n","lines":[{"text":"[[eat|↑ Eat]]","depth":0,"change":"added"}]}]}
```

Record items add `record_note`; incomplete drafts include `draft`, `missing[]`,
and `invalid[]`. `+stem` refs add `record.links` (parse) and
`record_note.links` / `note_files[].links` (capture), each paired with Bob’s
`links_copy` text when nonempty. Record-ref rows use string `group` plus `group_key`; exact stems at the token end select no row. Targets add identity. Album-index changes add `album_files[]`
(`path`, `state`, `before`, `after`). Creates add `walk_files[]` with changed
neighbours' original and final Markdown. Created `markdown` includes the walk
line; `body` stays authored. Updates omit `walk_files[]`. Damaged neighbours
warn `record_walk_damaged`. Signed notes add [`agent`](../records.md#agent-signed-notes). Dry runs match commits.

```bash
bob capture -f json --dry-run -- "$(printf '%s\n' 'Went back, still great @eat/ninja_sushi' '- status:: liked')"
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"dry_run":true,"kind":"record_update","placement":"updated","relative_target":"eat/ninja_sushi.md","note_files":[{"path":"eat/ninja_sushi.md","action":"update","record_type":"restaurant","properties":[{"key":"status","label":"Status","value":"liked","display":"💚 Liked","source":"typed","before":"to_try","before_display":"🔖 To try"}],"markdown":"---\n…\n","lines":[{"text":"- *2026-10-20 09:05* — Went back, still great","depth":0,"change":"added"}]}]}
```

Dates, links, URLs are strings. Empty optionals omit values. See
[Capture](../capture.md#record-notes).

```bash
bob capture-complete -n -c 16 -f json -- 'Ramen Nagi @eat/'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"cursor":16,"context":"record_value","record":{"type":"restaurant","dir":"eat","label":"Restaurant","field":"status","assist_version":1},"candidates":[{"replacement":"\n- status:: liked","value":"liked","display":"💚 Liked","kind":"choices","cursor_after":33,"continuation":{"cursor":33,"next_missing_field":true}}]}
```

Nested choices follow parent-before-children order; child candidates add `depth`
and ancestor `detail`. Flat/list fields and invalid outlines keep declaration order.
`record_field` adds optional `RecordFieldCandidate.description`. In
`record_value`, `description` describes the choice; `record.field_description`,
the field.

Accepting inserts `- status:: liked`. `-n` walks remaining required fields.
`-F visited` is the unfiltered named-field request (`record.edit`):

```bash
bob capture-complete -F visited -c 16 -f json -- 'Ramen Nagi @eat/'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"cursor":16,"context":"record_value","record":{"type":"restaurant","dir":"eat","label":"Restaurant","field":"visited","assist_version":1,"edit":{"replacement_range":{"start":16,"end":16},"replacement":"\n- visited:: ","cursor_after":29,"continuation":{"cursor":29,"next_missing_field":false}}},"candidates":[{"replacement":"\n- visited:: today","value":"today","display":"today","kind":"date","cursor_after":34}]}
```

`@` inserts `eat/` item-first (`continuation.next_missing_field:false`) or
`eat/ ` title-first (`true`). `@eat#` adds a `record_create` row:

```bash
bob capture-complete -c 5 -f json -- '@eat#'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"cursor":5,"replacement":{"start":0,"end":5},"context":"section","candidates":[{"kind":"record_create","replacement":"@eat/ ","label":"🍽️ New restaurant · eat/","route":"eat/","type":"restaurant","cursor_after":6,"continuation":{"cursor":6,"next_missing_field":true}},{"replacement":"@eat#Ideas","title":"Ideas","level":1}]}
```

Near-spellings warn `record_value_near` with no rewrite. Parse reports
`severity`/`code`/`message`/`range`; complete adds `authored`/`proposed`.
Parsed `pomodoro_past.links[]` has `route`/`block_id`, optional `active: true`
(`^`); source ranges are top-level `spans`. Aliases resolve at capture. Close
reports retained links and clock (`off_clock: true`; omitted/false means Worked).
The lexical `capture-parse` `segment` has `raw`, `kind: "clock"`,
`edge: "start"`/`"end"`, and `clock: "HHMM"`; it identifies the pin.
Execution reports resolved geometry and `window`. See
[past Pomodoros](../capture.md#recording-a-past-pomodoro) and
[Gap Time fills](../gap-time.md#fills).

```bash
bob capture-parse -f json -- 'Fix it %o:agent'
bob capture-parse -f json -- 'Fix it %o'
bob capture-complete -c 9 -f json -- 'Fix it %o'
bob capture-parse -f json -- 'Review %o:agent #off'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":50,"input":"Fix it %o:agent","body":"Fix it","mode":"task","needs":[],"spans":[{"start":7,"end":10,"kind":"task_tag_sigil"},{"start":10,"end":15,"kind":"task_tag","hue":"violet","tag":"#agent"}],"diagnostics":[]}
{"ok":true,"schema_version":1,"grammar":50,"input":"Fix it %o","body":"Fix it","mode":"incomplete","needs":["task_tag"],"spans":[{"start":7,"end":9,"kind":"task_tag_sigil"}],"diagnostics":[{"severity":"info","code":"incomplete_task_tag","message":"`%o` needs a tag now — `%o:off` writes #off","range":[7,9],"rewrite":{"start":7,"end":9,"replacement":"%o:off","label":"use %o:off"}}]}
{"ok":true,"schema_version":1,"grammar":50,"cursor":9,"replacement":{"start":7,"end":9},"context":"task_tag","initial_selection":"none","candidates":[{"tag":"#agent","name":"agent","origin":"builtin","accelerator":"a","hue":"violet","replacement":"%o:agent","cursor_after":15}]}
{"ok":true,"schema_version":1,"grammar":50,"input":"Review %o:agent #off","body":"Review %o:agent #off","mode":"task","needs":[],"spans":[],"diagnostics":[{"severity":"error","code":"misplaced_task_tag","message":"`%o:agent` stays task text because `#off` follows it — put the tag directive last","range":[7,15],"rewrite":{"start":7,"end":20,"replacement":"#off %o:agent","label":"put %o:agent last"}}]}
```

Grammar 50 drops `off_clock`/`agent_request` spans; adds codes
`tag_not_configured`/`tag_bob_owned`/`retired_agent_marker`/`misplaced_task_tag`/`tag_conflict`
(groups `clock`/`agent`).

`relation_label` rows include `label`, `key`, `count`, `replacement`,
`inverse`, `hide_replacement` (`||`). A typed query row is first (`typed`,
`existing`, `hidden`; `inverse` per §10). Hidden labels drop unless typed
exactly (`hidden: true`, `hidden_count`). A `||` probe keeps both pipes and
sets `one_off: true`.

### Album reports {#album-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob albums list` | `-f json` | Albums, groups, walks, issues, catalogs, track reports, `album_tracks_v1`/`album_subtracks_v1`/`album_choice_descriptions_v1`/`album_field_descriptions_v1`/`album_track_numbers_v1`/`record_batch_v1`/[`prose_albums_v1`](../records.md#the-prose-object)/[`prose_align_v1`](../records.md#aligning-sections-with-headings) | `schema_version: 1` | [Albums](../records.md#albums) |
| `bob albums check` | `-f json` | Same as list | `schema_version: 1` | [Albums](../records.md#albums) |
| `bob albums sync` | `-f json` | Index, walk, catalog, track changes, transaction results | `schema_version: 1` | [Albums](../records.md#syncing-records-indexes) |
| `bob albums tidy` | `-f json` | Tidied albums, counts, kept H1s, transaction results | `schema_version: 1` | [Tidying album titles](../records.md#tidying-album-titles) |
| `bob albums create` | `-f json` | `album`, `changed`, `changes[]`, `catalogs`, `commit`, `error` | `schema_version: 1` | [Albums](../records.md#creating-an-album) |
| `bob albums update` | `-f json` | Fingerprints, per-op results, `changes[]`, `inverse_ops`, outline `tracks` preview | `schema_version: 1` | [Album update](../records.md#updating-an-album-schema) |

See [Album tracks](../records.md#album-tracks).

### Record reports {#record-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob records show` | `-f json` | Schema for `TYPE`; with `STEM`, properties, identity, findings, full suggestions, fingerprint, walk group and stops. Refusals add `error.code` | `schema_version: 1` | [Reading one record](../records.md#reading-one-record) |
| `bob records check` | `-f json` | Types with findings, including `record_walk_stale`, `record_walk_damaged` | `schema_version: 1` | [`bob records`](../records.md#bob-records) |
| `bob records new` | `-f json` | Exact `markdown`, optional `album_index`, `walk_files[]` for changed neighbours, `record_walk_damaged`, [`agent`](../records.md#agent-signed-notes) | `schema_version: 1` | [`bob records`](../records.md#bob-records) |
| `bob records reorder` | `-f json` | `expect_records` response for one `order.move` | `schema_version: 1` | [Story order](../records.md#story-order) |
| `bob records tidy` | `-f json` | Tidied notes, restamp/removal counts, transaction results | `schema_version: 1` | [Tidying record Notes](../records.md#tidying-record-notes) |
| `bob records update` | `-i FILE -f json` | Guarded envelope: `changed[]`, `changes[]`, fingerprints, `inverse_ops`, groups, `consequence`, typed `error`; `expect_records` adds `records[]`, `inverse`, `stale_records[]`; prose albums add `prose`, `error.affected[]` | `schema_version: 1` | [One record](../records.md#updating-with-an-envelope), [several](../records.md#updating-several-records-at-once) |

### Area reports {#area-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob areas list` | `-f json` | Area tree, catalogs, findings, `contract_issues`, counts | `schema_version: 1` | [Areas](../areas.md#json) |
| `bob areas check` | `-f json` | Same as list | `schema_version: 1` | [Areas](../areas.md#json) |
| `bob areas sync` | `-f json` | Sync envelope | `schema_version: 1` | [Areas](../areas.md#sync) |

### Notebook reports {#notebook-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob notebooks list` | `-f json` | Notebooks, counts, issues, and host `catalogs` | `schema_version: 1` | [Notebooks](../notebooks.md#json) |
| `bob notebooks check` | `-f json` | Same report as list; `ok` reflects error findings | `schema_version: 1` | [Notebooks](../notebooks.md#json) |
| `bob notebooks sync`, `create` | `-f json` | Envelope: `ok`, `changes[]`, `commit`, `error`; `create` adds `notebook` | `schema_version: 1` | [Notebooks](../notebooks.md#sync) |

### Project reports {#project-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob projects list` | `-f json` | Projects, catalogs, findings, `contract_issues`, counts | `schema_version: 1` | [Projects](../projects.md#json-report) |
| `bob projects sync` | `-f json` | Lifecycle/catalog events, changes, findings, commit, sync, warnings; dry runs add diffs | `schema_version: 1` | [Projects](../projects.md#commands) |
| `bob projects cancel`, `reopen` | `-f json`; `-d` previews | `project`, `cascade`/`restore`, `pomodoro_links_removed`, `dependents_unblocked`, `write_images`, `commit`, `warnings`, `refusal` | `schema_version: 1` | [Project cancellation](../projects.md#cancelling-a-project) |

### Task log reports {#task-log-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob logs list` | `-f json` | Schedule/work/rotten/cancel/gap phrase catalog, matching, frecency, exclusions, warnings; `recency_precision`=`minute`; `last_used`=minute/date | `schema_version: 1` | [Log Recall](../log-recall.md) |

Capture may include `project_note.parent_catalog` (`path`, `action`) when the
parent catalog changes; dry runs set `dry_run: true`.

Task relation captures add per-item `absorbed_plain_links[]` when a
dependency removes plain links, with `{path, line, source, target,
dependency}` rows. Relation endpoints include `{path, line, block_id,
text}`; `dependency` is `source_waits_on_target` or
`target_waits_on_source`. A plain relation over an existing dependency
is reported as `relation_updates[].action: "unchanged"` with
`subsumed_by: "dependency"` and a
`plain_link_subsumed_by_dependency` warning. Naming the same resolved
target with a dependency sigil and a plain relation sigil in one item
refuses with `dependency_and_plain_link`. These fields are additive.

### Bank reports {#bank-reports}

`schema_version: 1`; [Bank JSON](../bank.md#json) with `day`/`week`/`quarter`/`iso_year`/`all_time` periods, `-s` `days`, `coverage`/`navigation`/`balances[]` ([Closing balances](../bank.md#closing-balances)). Bank rows carry `subscription`/`bank_recurring`/`subscription_candidate` with charge dates; `suggestion.source` gains `subscription`; `list`/`report` carry at most one bounded `bank_subscription_album_invalid` warning.
`report -c` adds [`charts`](../bank.md#report-charts) `{version, granularity, buckets[], groups[], categories}` for `week`/`quarter`/`iso_year`/`all_time` periods.
`subscriptions` adds `album`, `totals`, ledger entries, `issues`, `findings[]`.

### Session edits and successor offers

Per-item session payloads are unversioned:

| Operation | Payload |
| --- | --- |
| Named task landing | Destination endpoint `merged: {before, after, added}` when the destination gains the task's type; `task_theme` is omitted unless an explicit type marker reports its result or a MEET landing changes the task's type |
| `=/` split | `kind: "pomodoro_split"`, with `pomodoro_split: {path, entry_line, before, after, base, created, stayed_links}`; `created[]` contains `type`, `line`, `name`, and `moved_links` |
| `=*` merge | `kind: "pomodoro_merge"`, with `pomodoro_merge: {path, entry_line, before, after, source_role, explicit?, absorbed}`; `source_role` is `current`, `next_up`, or `named`, `explicit` is the equivalent fully named token when an implied choice round-trips, and `absorbed[]` contains `name`, `role` (`named` or `next`), `from_line`, `moved_lines`, and `dropped_duplicates` |

Both return batch `pomodoro_blocks`.
See [split](../capture.md#splitting-a-merged-pomodoro) and
[merge](../capture.md#merging-pomodoros).

Managed Done results include `keep_moving` beside `unblocked`.
See [keep-moving offers](../task-dependencies.md#1215-keep-moving-offers-leaf-projects).

Relation successors connect a completed or parked Pending task, without a
Task Link today, through a configured relation (such as `starts after`).
Selection is explicit. Fields:

| Location | Fields |
| --- | --- |
| `task_complete`, `pomodoro_close`, nested `relation_completes[].task_complete`, or a Pending-unlink capture item | `relation_successors[]` and `relation_held[]` are omitted when empty; `relation_check` (`checked` or `unavailable`) is present only when the lookup ran |
| A note-pull offered row | `offer.note` is the requested source, matching `pull_in.groups[].note`; `note_path` is the final home after a later move |
| An offered row with a relation reason | `relation: {label, key, event, after}`; `event` is `parked` or `done`, and `after[]` identifies the triggering tasks with `note_path`, `block_id`, and `text`. A relation-group row also has `offer.after`, a `note.md#^id` string |
| A held relation row | Task identity, the relation, and `reason`: `already_planned`, `already_started`, `blocked`, `hidden`, or `waits_for` |
| Batch `pull_in` | `supported`, `offer_count`, `choice` (`null`, `all`, `none`, or `subset`), `picked_count`; always-present `reqs: {supported, pending}`; optional `groups[]` and `copy: {title, capsule, glyph}` |
| `pull_in.groups[]` | `group`, optional `project` or note-pull `note`, requirement `kind`/`owner`/`rows` only on the `requirements` discriminator, `copy: {title, why?, tag?, fold?, glyph, scope?, history?, footer?, hint?}`, and optional `folded` counts; relation groups also carry `after: {key, note_path, block_id, text}`, `label`, and `event` |
| Batch `req_outcomes[]` | Applied requirement verdicts (`met`, `drop`, `carry`, `carry_pulled`); omitted when empty |

Empty `groups` and absent `copy` are omitted. Requirement groups carry
`kind: "requirements"` (clients switch on `kind`, fall back to `group`),
an opaque snapshot-bound `owner` (with `key`), one row per Pending req
(`offer` envelope, `req`, bob-authored `consequences`), canonical `copy`,
and historical `folded` counts only when nonzero; `req.parent_key` is
`null` at depth 1, `req_outcomes[].reason` appears only on a drop with a
nonblank reason, and `carried` appears only on a carry. See [successor JSON](../task-dependencies.md#125-reporting-model),
[requirements](../task-dependencies.md#1225-requirements-on-the-successor-card),
[conformance vectors](../task-dependencies.md#1226-rv-requirement-close-vectors), and
[relation events](../task-dependencies.md#1218-relation-successors-starts-after).

### Move-choice results

`bob capture -f json` successes return `move_choice` with `supported: true`;
refusals may include it. A `- ^^` slot adds `slots[]`. A valid dry run without
`-m` returns `answered: false` and `ok: true`, with none applied.

A draft has at most one choice slot. `item_line` is one-based;
`draft_range` is a half-open UTF-8 byte pair for `^^`.
`pomodoro_name` is optional. Bob supplies strings
in `copy`; `then` is a string or `null`. Example:

```json
{
  "move_choice": {
    "supported": true,
    "slots": [{
      "item": 1,
      "item_line": 4,
      "draft_range": [112, 114],
      "parent": "cash.md",
      "destination": "cash_goog_exit.md",
      "pomodoro_name": "ADMIN",
      "name_needs_link": false,
      "open_count": 25,
      "answered": false,
      "moved_count": 0,
      "linked_count": 0,
      "copy": {
        "title": "Move into cash_goog_exit.md",
        "subtitle": "from cash.md · 25 open",
        "slot": "Lands between “Pay the credit card” and “Book the lawyer”, in cash.md order",
        "leave": "Stays in cash.md",
        "ghost": "choose from cash.md's 25 open tasks on ↩",
        "band": "Asks about cash.md's 25 open tasks on ↩",
        "then": null
      },
      "rows": [{
        "key": "cash.md#^call-ms",
        "n": 2,
        "line": 12,
        "section": "Tasks",
        "block_id": "call-ms",
        "mint": null,
        "text": "Call Morgan Stanley about the 401k",
        "status_symbol": " ",
        "status_name": "Ready",
        "hidden": false,
        "scheduled": null,
        "pomodoro": null,
        "choices": [
          {"sigil": "^", "consequence": "Moves into cash_goog_exit.md", "adds_link": false},
          {"sigil": ":", "consequence": "Moves in · becomes Next · links under ADMIN", "adds_link": true}
        ],
        "locked": null,
        "disabled_reason": null,
        "answer": null
      }]
    }]
  }
}
```

Rows follow shared movable-root eligibility in parent order; every field is
present (`null` when inapplicable). Repeatable `-m, --move-in` values union
selections: numbers or keys move (`^`); a leading `:` also links; `all` /
`none` select every enabled unlocked row or none. These write-free refusals
follow Pomodoro-override, lexical, and move-bullet refusals, before
`pull_in_choice_required` and `inbox_route_choice_required`:

| Code | Trigger |
| --- | --- |
| `move_choice_unasked` | `-m` is supplied but the draft has no `- ^^` |
| `move_choice_empty` | No selectable rows; a dry run instead reports a warning and stays `ok: true` |
| `move_choice_required` | A real run has `- ^^` but no `-m` answer |
| `move_choice_conflict` | Duplicate row answers conflict, or `none`/`all` is combined with other picks |
| `move_choice_stale` | A number or key no longer resolves; the refusal carries fresh rows |
| `move_choice_refused` | The answer selects a locked or disabled row |
| `unused_project_note_pomodoro` | A required `#name` has no link after applying the answers |

Exit codes match the pull-in and inbox-route refusals.

### Inbox-routing results

`inbox_route` includes `supported: true`, `candidate_count`, `routed_count`,
`kept_count`, and `candidates`: existing top-level inbox tasks whose own or nested
task status changes.
Each has `key`, 1-based `n`, before/after status, `answer`, and
`outcome` (`pending`/`kept`/`moved`). Only nonempty candidates add `destinations`.
Dry runs include these fields. See [Inbox routing](../capture.md#routing-inbox-tasks-out).

Bare queued URLs: `ref_parent_required` ([contract](../capture.md#saving-links-to-your-reading-queue)).

### Mail-close results

Guarded Gmail Task closes add `mail_close` (`digest`, `verb`, card copy,
`confirm`, uncapped `tasks[]`). Real runs refuse unless
`-C, --mail-close DIGEST` matches. See
[Confirming email-task closes](../capture.md#confirming-email-task-closes).

### Similar-task draft results

`bob capture-related -f json -- DRAFT` returns `items[]` for task/record-creating
items; `index` is the draft position. Templates and drafts creating neither
return `items: []`.

| Field | Wire representation |
| --- | --- |
| `range` | Half-open `{start, end}` UTF-8 byte offsets for the item in the submitted draft |
| `route_range` | The item's own destination-token range; omitted when absent |
| `discard_range` | Range for removing the item and adjacent separator; omitted when the item has authored children |
| `marker_at` | UTF-8 byte offset for inserting an action marker |
| `matches[].matched_ranges` | Array of half-open `[start, end]` UTF-8 byte pairs in that match's clean `title` |
| `matches[].band` | `same_title`, `possible_duplicate`, `similar`, `closed_duplicate`, or `hold` |
| `matches[].actions`, `matches[].default_action` | Available actions and the recommended default; clients apply draft edits only after user selection |
| `matches[].replacements` | Present for targets with block IDs; ID-less targets use `requires_block_id` and `block_id_suggestions` |
| `matches[].scope` + record fields | Record rows only (`scope` `"record"`): type, stem, status/fields, `add_to` |
| `linked` | Keys already referenced by the item, with their link kind |

Drafts omit scores; [capture-related](../capture.md#bob-capture-related)
defines actions, eligibility, and errors.

## Plan, readiness, freshness, and stats

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob plan` | `-f json` | Date, status, caps, Today tasks and root counts, lane counts, additive `snoozed` meter/forecast, and `warnings` | `schema_version: 3` | [Plan](../plan.md#snoozed-forecast) |
| `bob ready` | `-f json` | Per-note Ready lane against `max_ready_per_note` | `schema_version: 1` | [Plan](../plan.md) |
| `bob freshness` and `bob freshness list` | `-f json` | Review queue (`config` stages/limits; per-row `keeps`/`decide`/`stage`/`stage_rank`/`stage_total`) | `schema_version: 16` | [Freshness](../freshness.md) |
| `bob freshness seed` | `-f json` | Seed dry-run: stamped counts, buckets, skipped | `schema_version: 16` | [Freshness](../freshness.md) |
| `bob gaps list` | `-f json` | `day_span`, `gaps[]`, `stale_empty` | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps check` | `-f json` | `days[]` findings, `empty` counts | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps note` | `-f json` | `date`, `note`; moves add `moved_from` | `schema_version: 1` | [Gap Notes](../gap-notes.md#cli) |
| `bob gaps offer` | `-f json` | `threshold_minutes`, `offer` | `schema_version: 1` | [Gap Notes](../gap-notes.md#offer-rule) |
| `bob gaps sync` | `-f json` | `dry_run`, `days[]` | `schema_version: 1` | [Gap Notes](../gap-notes.md#empty-gap-bullets) |
| `bob walks` | `-f json` | `s`/`w`/`b` attention (`available`, `attention`, `tier`, `label`; family extras) | `schema_version: 1` | [Walk attention](../walks.md) |
| `bob stats overview` | `-f json` | Glance plus `gap_time`, including phrase totals in `by_note` | `schema_version: 1` | [Stats](../stats.md) |
| `bob stats show` | `-f json` | Metric details plus `day_spans` | `schema_version: 1` | [Stats](../stats.md), [Gap Time](../gap-time.md) |
| `bob stats metrics` | `-f json` | Catalog with `gaps`/`coverage` | `schema_version: 1` | [Stats](../stats.md) |

Do not copy the freshness `16` onto stored files: it is the command
envelope version.

## Period notes

Period JSON uses `schema_version: 1`; brief successes use `3` and
`brief_version: "brief v3"` (error envelopes keep `schema_version:
1`). Day briefs carry the `day v1` instruction object; period briefs
carry the matching `weekly v3` kind. `show`, `brief`, and `draft`
accept `yesterday`, `last-day`, `last-week`, `last-quarter`,
`last-year`, and the other day/period subject forms.

| Command | Flag | Shape | Contract |
| --- | --- | --- | --- |
| `bob periods` and `bob periods list` | `-f json` | `rows[]` with identity, path, review state, Summary; `-p` adds `problems[]` | [CLI](../periods.md#cli-so-far) |
| `bob periods ensure` | `-f json` | `created`, `filled`, `existing`, `dry_run`; `-R` reports `refreshed`, `skipped_reflected`, `up_to_date`, commit | [CLI](../periods.md#cli-so-far) |
| `bob periods show` | `-f json` | Days: `subject`, `intentions`, `summary`, `summary_state`, `reflection`, `review_state`, warnings. Periods: note metadata, navigation, six facts (Gaps: pooled coverage), lanes, `charts.when`, columns, groups, children, catalogs, warnings | [Reports](../periods.md#period-reports), [Daily subjects](../periods.md#daily-subjects-and-guarded-field-updates) |
| `bob periods brief` | `-f json` (default Markdown) | Instructions, header, intentions, facts (Gap Time, ranked day gaps), time, period parts, grouped completions, open work, Bryan's words, prior-day summary, events, v3 neighbours, week day summaries with coverage, off-clock, caveats | [Agent briefs](../periods.md#agent-briefs-brief-v3) |
| `bob periods draft` | `-f json` | `id`, `words`, actual `review_state`, additive `summary_state`; refusals carry `error` | [Drafting reviews](../periods.md#drafting-reviews) |
| `bob periods update` | `-i FILE` (`-` for stdin), `-f json`; `-n` previews | Subject, dry-run/changed flags, before/after fields and fingerprints, inverse operations, warnings | [Guarded field updates](../periods.md#daily-subjects-and-guarded-field-updates) |
| `bob periods migrate` | `-f json` | Dry-run/write status, path changes, skipped navigation, sample diff, ISO years, commit | [Migration](../periods.md#migration) |

## Note properties

Both commands use `schema_version: 1` and `ok`. NOTE is an existing
vault-relative Markdown path (optional `.md`) or an absolute path inside the vault.

| Command | Flag | Shape | Contract |
| --- | --- | --- | --- |
| `bob props show NOTE` | `-f json` | Path, note kind, `props_v1` plus the kind-specific `props_contract_v1` or `props_ref_contract_v1`, semantic fingerprint, frontmatter state, ordered properties with values, kinds, styles, ownership roles, diagnostics, settings `contract` | [Show report](../props.md#show-report), [Settings contract](../props.md#settings-contract), [Reference settings](../props.md#reference-settings) |
| `bob props update NOTE` | `-i FILE` (`-` for stdin), `-f json`; `-d` previews | Path, dry-run/changed flags, before/after fingerprints, inverse operations, frontmatter diff, warnings, `effects`, resulting properties, settings `contract` on area/project/reference notes | [Update envelope](../props.md#update-envelope-and-operations), [Settings contract](../props.md#settings-contract), [Reference settings](../props.md#reference-settings) |

`show` may succeed with damaged YAML; frontmatter state and diagnostics identify
repairs needed. An update's `expect` comes from `show`'s fingerprint, identifying
the property values read. Stale fingerprints and edits to owned keys are refused.
Neither command commits or syncs the vault.

## Task types and relation labels

Bare `bob types` and `bob relations` run their `list` command. Lists read
the vault and may update disposable local caches. Hide, unhide, and color
commands write preference journals; rename, split, and migrate preview with `-d` and
otherwise rewrite matching vault content in a verified transaction.

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob types list` | `-f json` | `today`, `window_days`, `counts`, `themes` (optional `lead`), hue-collision `hints`, `renamed_reappeared`, and `warnings`; no success `ok` field | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types hide`, `bob types unhide` | `-f json` | `ok`, `hidden` or `unhidden` names, and `via` | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types color` | `-f json` | `ok`, `name`, `hue`, `pinned`, and `via`; `auto` returns `hue: null` and `pinned: false` | `schema_version: 1` | [Task types](../task-types.md#json-contract) |
| `bob types migrate` | `-f json` | `fields`, `defaults`, `files` (`{path, fields, defaults}`), `needs_repair`, `conflicts`; writes add `mode`, `commit`, and `sync` | `schema_version: 1` | [Migrating theme spellings](../task-types.md#migrating-theme-spellings) |
| `bob types rename` | `-f json` | `mode`, `changed`, `from`, `to`, `merge`, affected `files` and `entries`, `state`, `color`, `commit`, `sync`, and `warnings` | `schema_version: 1` | [Global rename](../task-types.md#pt10-global-rename) |
| `bob types split` | `-f json` | template: `mode: "template"`, `theme`, `entries`; preview/write: `mode`, `theme`, `targets` (`new`, `exempt`), `kept`, `unmapped`, `remaining`, `files` with `{line, ref, before, after}`, `commit`, `sync`, and `warnings` | `schema_version: 1` | [Split by entry](../task-types.md#pt11-split-by-entry) |
| `bob relations list` | `-f json` | `ok`, `counts`, `labels` with spelling variants and replacement strings, `renamed_reappeared`, and `warnings`. Rows carry `cancels_source`, `completes_source`, `moves_dependents`, and `configured`; `-a` includes zero-use configured labels. Top-level `cancel_labels` / `complete_labels` / `moving_labels` count configured effects | `schema_version: 1` | [Relation vocabulary](../task-relations.md#rv7-contracts), [cancel labels](../task-relations.md#17-cancel-labels), [complete labels](../task-relations.md#18-complete-labels) |
| `bob relations hide`, `bob relations unhide` | `-f json` | `ok`, `hidden` or `unhidden` names, and `via` | `schema_version: 1` | [Relation vocabulary](../task-relations.md#rv7-contracts) |
| `bob attachments import` | `-f json` | `attachments` (`{source, display, saved, kind (image\|video\|file), reused, embed, size_bytes, sha256}`), `warnings` (`string[]`); errors: `missing`, `not_a_file`, `not_absolute`, `too_many`, `too_large`, `not_synced`, `lock_busy`, `io` | `schema_version: 1` | [Attachment origins](../attachments.md#bob-attachments) |
| `bob attachments origin` | `-f json` | `path`, `origin` (`{source, display, host, ts, via, state}`) or `null`, and `warnings` | `schema_version: 1` | [Attachment origins](../attachments.md#resolution) |
| `bob relations rename` | `-f json` | Rename plan: affected files/lines, counts, preferences, inverse labels, commit/sync, warnings. `-r` adds `reversed`, relation `moves[]`, and `minted_block_ids[]`; task lines are one-based | `schema_version: 1` | [Rename transaction](../task-relations.md#rv8-the-rename-transaction), [Reversing a label](../task-relations.md#rv10-reversing-a-label) |
| `bob task relate` | `-f json` | Relation changes, pull-in, lifecycle results, errors, additive `planned_paths`/`write_images` (`{path, before_sha256, after_sha256}`, lowercase SHA-256, `null` if missing) | `schema_version: 1` | [Task relate](../task-relations.md#md9-bob-task-relate) |

Theme fields: `themes`, `theme_refs`, `added_theme_refs`, `theme_hues`.
`bob plan` schema 3; capture unversioned.

## Tasks, reconciliation, and queries

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob task move` | `-f json` | Move plan and repaired-link report | `schema_version: 1` | [Task move](../task-move.md) |
| `bob task restore` | `-f json` | Same move report for an archive source: `moves[]` carries the bound or `-d` destination, `status_symbol` reflects `--reopen`, commit subject is `bob task restore …` | `schema_version: 1` | [Task archive](../task-archive.md#restore) |
| `bob task archive` | `-f json` | Moves, holds, skips, link repairs, renames, diagnostics, Git and exit results; `-n` previews | `schema_version: 2` | [Task archive](../task-archive.md#json) |
| `bob task merge` | `-f json` | `merges[]` with source, target, outcome, repaired dependencies and links; `pull_in` counts; write paths, Git results, and error | `schema_version: 1` | [Task merge](../task-merge.md#9-command-line) |
| `bob task rename-drawer` | `-f json` | Rename plan (`OLD NEW`) for whole-bold task drawers and eligible project sections | `schema_version: 1` | [Renaming drawers](../task-requirements.md#35-renaming-drawers) |
| `bob task split` | `-f json` | `candidates[]`, `splits[]` with owner, new tasks, stubs, placement, cursor, notice, and clamped counts; write paths, Git results, and error | `schema_version: 1` | [Task split](../task-split.md#3-command-line) |
| `bob task tidy` | `-f json` | Routes, `settle`, sorted `settling` paths, counts including `notes_settling`/`minutes_repaired`, per-file task changes with before/after lines, commit, sync, warnings, I/O errors, error | `schema_version: 1` | [Tidying task blocks](../task-requirements.md#34-tidying-task-blocks) |
| `bob task reconcile` (aliases `task-status-hooks`, `mark-next-tasks`) | `-f json` | Lanes, `sorted_pomodoros`/`gap_notes_moved`/`gap_bullets_added`/`gap_bullets_pruned` | Unversioned | [Task Status Hooks](../task-status-hooks.md) |
| `bob task reroll` (alias `randomize`) | `-f json` | Re-roll plan and per-task outcomes | `schema_version: 1` | [Randomize](../randomize.md) |
| `bob query` | `-f json` (default is `paths`) | `engine`, `query_kind`, `format`, `paths`, `result`, and `warnings` | Unversioned | [Bob query](../dataview.md) |
| `bob snooze` (`list`, `add`, `drop`, `wake`) | `-f json` | Queue rows (including `wake_notice_eligible`), add/drop results, and wake batches; deferred writes keep verb keys; list includes `wake_notice_version: 1` and canonical `vault_root`; wake receipts record the notification channel and vault identity | `schema_version: 1` | [Snoozed tasks](../snooze.md#cli) |
| `bob prose format`, `adopt`, `list`, `outline` | `-f json` | `prose_diff_v1`, `prose_snapshots_v1`, `prose_snapshot_write_v1`; format history; list omits `edits` | `schema_version: 1` | [Prose JSON](../prose.md#json-articleplan-v1) |
| `bob prose cues` | `-f json` | `albums[].prose` alone; `-s` narrows | Unversioned | [The `prose` object](../records.md#the-prose-object) |
| `bob prose snapshot`, `snapshots`, `diff` | `-f json` | Versions and reading-copy outcomes; `--print` verified bytes; `--snapshot` retries; `--recover` exact matches; word-level `prose_diff_v1` | `schema_version: 1` | [Prose snapshots](../prose.md#snapshots) |
| `bob prose extract`, `inline`, `align` | `-f json` | ProseConversion (optional `summary`) or [align plan](../records.md#aligning-sections-with-headings); preview unless `-w` | `schema_version: 1` | [ProseConversion](../prose.md#json-proseconversion-v1) |

`bob articles` aliases `bob prose`. `bob nightly` has no JSON flag.
[`bob agents`](../agents.md#json): `schema_version: 1`.

## References, jobs, Keep, plugins, and status

`ref find/list/show` rows contain `book: null` or a [book](../books.md#json)
summary `{project, chapters: {total, read, skipped, current}}`.
Only `show` adds nonempty `chapters.rows`.

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob audible search` | `--json` / `-j` | Ranked hits plus `filed_stem`; empty `[]` exits 1 | Unversioned | [Audible](../highlights-create.md#audible) |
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
| `bob gkeep` and `bob gkeep list` | `-f json` (default is `table`) | Keep inbox notes with counts and error hints | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep doctor` | `-f json` | Adapter and credential diagnosis | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep migrate-markers` | `-f json` | Marker-removal plan | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep migrate-tasks` | `-f json` | Link-repair plan for open tasks | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep pull` | `-f json` | Inbox import report | `schema_version: 1` | [Bob Gkeep](../gkeep.md) |
| `bob gkeep status` | `-f json` | Cached pull count, check state, inbox count; `keep.indicator`: `show`, `tone`, `count`, `reason`, `label`, `lines` | `schema_version: 1` | [Keep indicator](../gkeep.md#keep-indicator) |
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
| `bob vault-sync status` | `--json` / `-j` | Direct `StatusRecord`: attempt/success times, local/remote SHAs, commit/retry/duration counts, conflicts, interrupted-operation recovery, errors, clobbers, and pending/recent task losses with restore hints | Unversioned (no `ok`, no `schema_version`) | [Vault Git sync](../vault-git-sync.md) |
| `bob tick` | `-f json`; `-d` preview, `-s` status | Host/vault/trigger/times, `exit_code`, ordered `steps[]`: outcomes (`ok`, `failed`, `waiting`, `skipped`), reasons, summaries, gates, history. Two-hour contention becomes `failed`/`stalled`; gate waits never escalate. Views add `mode`; plans add `would_run`. No top-level `ok`. | `schema_version: 1` | [Results and recovery](../tick.md#results-and-recovery) |
| `bob completion status` | `--json` / `-j` | Protocol, executable, and per-shell install state | `schema_version: 1`, `protocol: 1` | [Completion](../completion.md) |

## Other structured formats

These public non-JSON formats use their own flags.

| Format | Command and flag | Shape |
| --- | --- | --- |
| CSV | `bob stats overview -f csv`, `bob stats show -f csv` | Same report rows as JSON, comma-separated |
| TSV | `bob ref migrate-tasks -f tsv` | Migration plan rows for spreadsheets |
| Table | `bob plugins -f table`, `bob gkeep -f table`, `bob gcal calendars -f table` | Human tables; the default for those families |
| Markdown | `bob query -f markdown`, `bob ref find -f markdown`, `bob ref list -f markdown`, `bob ref show -f markdown` | Rendered notes output |
| Paths | `bob query` default (`-f paths`) | Newline-separated vault paths |

## Related

- [Your first Bob day](../start/first-bob-day.md)
- [Capture syntax](capture-syntax.md) for the tokens these envelopes describe.
- [CLI reference](cli/index.md) for the exact flags of every command.
- [Configuration and environment](configuration.md) for `BOB_*` names used above.
