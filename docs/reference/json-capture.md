---
title: Capture JSON outputs
description: Machine-readable capture and protocol contracts.
---

# Capture JSON outputs

`bob capture -f json` returns the first item at top level and in `captures[]`.

## Capture and protocol helpers

Parse, complete and rewrite never submit. `capture-rewrite -C` can save clips.
Preview ID and name writes with `-d`.

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob clipboard` | `-f json` | Read-only selection and provider diagnostics without clipboard text (`would_succeed`, ages or refusal `code` and message) | `schema_version: 1` | [Capture](../capture.md#clipboard) |
| `bob capture` | `-f json` | Item previews, block changes, `copy_text`, optional `clip_sha256` and `gap_note` | Unversioned (`ok`, no `schema_version`) | [Capture JSON](../capture.md#input-stdin-and-json-output), [Gap Notes](../gap-notes.md#capture), [capture snooze](#capture-snooze), [task requirements](../task-requirements.md#5-authoring), [Mail-close results](#mail-close-results), [Question results](#question-results), [Agent TODO results](#agent-todo-results), [`agent_ids`](../agents.md#agent-ids-json) |
| `bob capture-parse` | `-f json` | Modes, spans, needs, diagnostics; `grammar: 70`; SASE payload byte ranges and source mapping; SASE machine spans; optional [`todo_marks`](../capture.md#parse-todo-marks); always [`spelling.words`](../capture.md#parse-spelling-words), last. | `schema_version: 1` | [Capture parse](../capture.md#bob-capture-parse) |
| `bob capture-complete` | `-f json` | `grammar: 70`, contexts, candidates, ranges, effects; `-D` prepends `in_draft` rows to the dependency, relation, and `((` pickers, with optional `draft_edits`, `final_cursor`, and `action_summary`; completion is empty inside opaque SASE payloads, and picks outside payloads leave them alone; optional `route_scope` (`description`, `broader`, `legend`), `auto_apply`, and row `role`/`accelerator`/[`closed_at`](../task-instants.md#json); `-g tasks` and `-g notes` search the [Go To rows](../capture.md#capture-complete-goto) with a plain query; `-O` adds `omitted_closed_tasks`; `-C` adds row `closed`/`closed_at` on `task_goto`, `relation_to`, `relation_from`, and `wikilink_task`; optional [`agent_ids`](../agents.md#agent-ids-json) and open-task [`marks`](../capture.md#picker-marks) | `schema_version: 1` | [Capture completion](../capture.md#bob-capture-complete) |
| `bob capture-pomodoro-name` | `-f json` | Name write (or `-d` plan) for one open Pomodoro, plus optional `warnings`, `retyped[]`, and `merged` | `schema_version: 1` | [Capture](../capture.md) |
| `bob capture-pomodoros` | `-f json` | Ledger, warnings, `max_task_link_count`, optional `start_token`; `--tasks` adds agendas, `plan_budget`, `day_span` (including `start_now` during today's open gap), `today_walk` over the link cap, [TODO](../task-todos.md) `todo_marks`/`todo`, and task [`marks`](../capture.md#agenda-marks) | `schema_version: 1` | [Discovery](../capture.md#discovery-commands), [Walk attention](../walks.md#t-today), [Gap Time](../gap-time.md), [Snoozed tasks](../snooze.md), [Pomodoro homes](../pomodoro-homes.md) |
| `bob capture-lexicon` | `-f json` | `min_notes`, `count`, sorted unique lowercase vault `words` in ≥`N` notes | `schema_version: 1` | [Capture](../capture.md#bob-capture-lexicon) |
| `bob capture-related` | `-f json` | Similar tasks or same-folder records, UTF-8 draft anchors, actions, already-linked tasks, optional open-task [`marks`](../capture.md#related-marks); `--query` ranks titles | `schema_version: 1` | [Capture](../capture.md#bob-capture-related) |
| `bob capture-rewrite` | `-f json` | `input`, `text`, `changed`, `cursor`, `rule` (including `expand_clip`, `expand_drawer_marker`, and `expand_req_marker`), `edits`, optional `fill` and `alias`; unchanged cursor requests add `sigil_alias_tip`; `-C` reads the clipboard and adds `notice_code` when it can't expand a `%c*` | `schema_version: 1` | [Capture-rewrite contract](../capture.md#bob-capture-rewrite) |
| `bob capture-sections` | `-f json` | `route`, `count`, `sections[]` (`title`, `level`), excluding `Tasks`, its status groups and generated catalogs | Unversioned (`ok`, no `schema_version`) | [Section bullets](../capture.md#section-bullets) |
| `bob capture-split` | `-f json` | [Split](#capture-split) | `schema_version: 1` | [Capture](../capture.md#bob-capture-split) |
| `bob capture-targets` | `-f json` | `bob_dir`, `count`, `targets` (`is_inbox` per row, optional `sase_project`); notebook `kind: "notebook"`. Record rows: `kind: "record"`, `type` (album noun), optional `emoji`, `count`. Albums add `title`, `summary`/`owner`, `breadcrumb` | Unversioned (`ok`, no `schema_version`) | [Capture](../capture.md#record-notes) |
| `bob capture-task-id` | `-f json` | ID write (or `-d` plan) plus `note_path` and picker `*_replacement` strings; notebook notes add `item_kind: "note"` and `parent_replacement: "@nb+ID"` | `schema_version: 1` | [Capture](../capture.md) |
| `bob capture-draft` | `-f json` | [Task draft](#capture-draft) | `schema_version: 1` | [Capture draft](../capture.md#bob-capture-draft) |
| `bob capture-drawers` | `-f json` | Whole-bold direct-child drawers, catalog recents; rows include `marker` (`bold`) and project-note sections use `section` | `schema_version: 1` | [Task drawers](../task-drawers.md) |
| `bob capture-tasks` | `-f json` | Note’s open tasks, block IDs and statuses; `note_path` when parked | Unversioned (`ok`, no `schema_version`) | [Capture](../capture.md) |
| `bob capture-templates list` | `-f json` | Saved-template shelf entries | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates save` | `-f json` | Saved definition, shelf position | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates show` | `-f json` | One saved definition | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates delete` | `-f json` | Removed entries, remaining count | `schema_version: 1` | [Capture](../capture.md#saved-templates) |
| `bob capture-templates clear` | `-f json` | Cleared count | `schema_version: 1` | [Capture](../capture.md#saved-templates) |

[Parked tasks](../idea-notes.md#finding-a-task) return their idea note's `route`;
[pickers](../idea-notes.md#in-the-pickers) use the owner's.

`preview_rows[]` give `text`, `depth` and `role` (`section` for headings
and blank lines). Edits use `task_blocks`, `pomodoro_blocks` or `section_blocks`.

[`todo_marks`](../capture.md#preview-todos) locates [TODOs](../task-todos.md)
by preview or task-block line (`todo`, `task_line_todo_marks`).
[`marks`](../capture.md#preview-marks) adds task marks (plus `link_range` on ledger links).
Requirement rows in `task_blocks`, `capture-pomodoros --tasks` and
`pull_in.groups[].rows[]` include [`req.created_at`](../task-instants.md#requirement-readers)
only for valid timestamps (`YYYY-MM-DDTHH:MM`).

`clip` summarizes `clips[]` (`site`, `anchor`, `target`, `clip`).
`clip_sha256` covers live and [saved clips](../capture.md#saved-clips).
Each `%c:<name>` clip adds `pinned` (`name`, UTC `at`).
`mode: "snippet"` adds the `snippet` path and
[`snippet_preview`](../capture.md#input-stdin-and-json-output).

`task_line` includes [note stamps](../capture.md#task-note-stamps); `text`
doesn't.

Only real Gap Note captures add `gap_note`
(`threshold_minutes`, `offer`, `written`, `moved` when non-empty);
both nullable keys stay. `moved[]` carries `from`, `at`, `text`,
`line`, `start`, `end`, `minutes`, and `open`. Line numbers are final,
dry runs included.
Body-free Gmail previews follow the [Gmail-link contract](../capture.md#gmail-links).

### Capture draft

```json
{
  "ok": true,
  "schema_version": 1,
  "grammar": 70,
  "line": 12,
  "text": "Fix the parser\n- [ ] Handle CRLF\n- **Test ideas**\n  - Try an empty file",
  "left_out": [{ "kind": "subtask", "count": 1 }],
  "raised": 0,
  "notices": ["Left out 1 subtask"],
  "insert": {
    "after_line": 2,
    "text": "\n\nFix the parser\n- [ ] Handle CRLF\n- **Test ideas**\n  - Try an empty file",
    "caret_line": 4
  }
}
```

`-a` adds `insert`; [how to apply it](../capture.md#capture-draft-json).

Refusals exit nonzero without `text` or `insert`.

```json
{
  "ok": false,
  "schema_version": 1,
  "grammar": 70,
  "line": 12,
  "code": "draft_not_exact",
  "message": "Line 12 · Would close a Pomodoro."
}
```

### Capture split

```json
{
  "ok": true,
  "schema_version": 1,
  "grammar": 70,
  "count": 3,
  "item": {
    "index": 2,
    "range": { "start": 19, "end": 59 },
    "context": 0,
    "text": "Call the bank @cash\n- ask for the number",
    "cursor": 10
  },
  "rest": {
    "text": "Buy milk @errands\n\nFix the bike @+",
    "cursor": 34,
    "count": 2
  }
}
```

[Fields and refusals](../capture.md#capture-split-json):

```json
{
  "ok": false,
  "schema_version": 1,
  "grammar": 70,
  "count": 2,
  "item": { "index": 1, "range": { "start": 0, "end": 12 } },
  "code": "split_linked",
  "message": "“Fix the bike” waits on this one (&-). Capture both together."
}
```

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
{"ok":true,"schema_version":1,"grammar":70,"input":"Ramen Nagi @eat/","body":"Ramen Nagi","mode":"record_note","route":"eat","needs":["record_value"],"record":{"action":"create","type":"restaurant","label":"Restaurant","dir":"eat","path":"eat/ramen_nagi.md","stem":"ramen_nagi","stem_source":"title","title":"Ramen Nagi","missing":["status","category","location"],"notes":0,"assist_version":1,"fields":[{"key":"status","kind":"choices","required":true,"state":"missing"}]}}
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
and `invalid[]`. Field rows add `source` (`"typed"`, `"default"`, or `"rule"`)
and, when a [choice-field rule](../records.md#choice-field-rules) filled the
value, additive `rule_by: {field, field_label, choice, choice_label}`.
`+stem` refs add `record.links` (parse) and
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
{"ok":true,"schema_version":1,"grammar":70,"cursor":16,"context":"record_value","record":{"type":"restaurant","dir":"eat","label":"Restaurant","field":"status","assist_version":1},"candidates":[{"replacement":"\n- status:: liked","value":"liked","display":"💚 Liked","kind":"choices","cursor_after":33,"continuation":{"cursor":33,"next_missing_field":true}}]}
```

Nested choices follow parent-before-children order; children add `depth` and
ancestor `detail`. Flat/list fields and invalid outlines keep declaration order.
Choice candidates with [rules](../records.md#choice-field-rules) add
`rule_effects` (`effect`, `field`, `field_label`, optional `value`/`display`).
`values: area` candidates add `hue` and breadcrumb `detail`.
`record_field` adds optional `RecordFieldCandidate.description`. In
`record_value`, `description` describes the choice; `record.field_description`,
the field.

Accepting inserts `- status:: liked`. `-n` walks remaining required fields.
`-F visited` is the unfiltered named-field request (`record.edit`):

```bash
bob capture-complete -F visited -c 16 -f json -- 'Ramen Nagi @eat/'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"cursor":16,"context":"record_value","record":{"type":"restaurant","dir":"eat","label":"Restaurant","field":"visited","assist_version":1,"edit":{"replacement_range":{"start":16,"end":16},"replacement":"\n- visited:: ","cursor_after":29,"continuation":{"cursor":29,"next_missing_field":false}}},"candidates":[{"replacement":"\n- visited:: today","value":"today","display":"today","kind":"date","cursor_after":34}]}
```

`@` inserts `eat/` item-first (`continuation.next_missing_field:false`) or
`eat/ ` title-first (`true`). After `>` it inserts `eat/`; rows add
[`consequence`](../capture.md#capture-complete-transfers). `@eat#` adds a
`record_create` row:

```bash
bob capture-complete -c 5 -f json -- '@eat#'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"cursor":5,"replacement":{"start":0,"end":5},"context":"section","candidates":[{"kind":"record_create","replacement":"@eat/ ","label":"🍽️ New restaurant · eat/","route":"eat/","type":"restaurant","cursor_after":6,"continuation":{"cursor":6,"next_missing_field":true}},{"replacement":"@eat#Ideas","title":"Ideas","level":1}]}
```

Near-spellings warn `record_value_near` without rewriting. Parse reports
`severity`/`code`/`message`/`range`; complete adds `authored`/`proposed`.

### Past Pomodoro links and clock pins

Parsed `pomodoro_past.links[]` has `route`/`block_id`, optional `active: true`
(`^`); source ranges are top-level `spans`. Aliases resolve at capture. Close
reports retained links and clock (`off_clock: true`; omitted/false means Worked).
The lexical `capture-parse` `segment` identifies the pin: `raw`,
`kind: "clock"`, `edge: "start"`/`"end"`, and `clock: "HHMM"`.
Execution reports resolved geometry and `window`. See
[past Pomodoros](../capture.md#recording-a-past-pomodoro) and
[Gap Time fills](../gap-time.md#fills).

### Task tags

`capture-parse` reports `mode: "task"` for a new task,
`mode: "task_tag"` for one `@route+id` target with only tags, and
`sub_bullet` [with notes](../capture.md#task-edit). Retired `#agent_plan` and `#agent_research` requests refuse with
`retired_agent_tag` and teach the recipe replacement. With the built-in
catalog, `capture-complete` proposes
[`%o:off` for `%o:of`](../capture.md#tag-expansion). Submit the expanded
name to `bob capture`.

```bash
bob capture-complete -c 16 -f json -- '@work+prep %o:of'
bob capture-parse -f json -- '@work+prep %o:off'
```

```text { .no-copy title="Output (selected fields)" }
{"context":"task_tag","query":"of","replacement":{"start":11,"end":16},"auto_apply":{"index":0,"peel":{"text":"%o:o","cursor_after":15},"overtype":"f"},"candidates":[{"tag":"#off","replacement":"%o:off","cursor_after":17}]}
{"ok":true,"schema_version":1,"grammar":70,"mode":"task_tag","route":"work","block_id":"prep","body":"","needs":[],"diagnostics":[]}
```

For an existing task, `bob capture` reports `kind: "task_tag"`, `block_id`,
`previous_task_line`, and the final `task_line`. The `placement` is
`updated` or `unchanged`. The edited block lists `tag_edited` in
`task_blocks[].roles[]`. The edit leaves the Pomodoro ledger alone.

For new tasks, these examples cover a resolved tag, an incomplete name,
the menu, and a misplaced directive.

```bash
bob capture-parse -f json -- 'Fix it %o:agent'
bob capture-parse -f json -- 'Fix it %o'
bob capture-complete -c 9 -f json -- 'Fix it %o'
bob capture-parse -f json -- 'Review %o:agent #off'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"input":"Fix it %o:agent","body":"Fix it","mode":"task","needs":[],"spans":[{"start":7,"end":10,"kind":"task_tag_sigil"},{"start":10,"end":15,"kind":"task_tag","hue":"violet","tag":"#agent"}],"diagnostics":[]}
{"ok":true,"schema_version":1,"grammar":70,"input":"Fix it %o","body":"Fix it","mode":"incomplete","needs":["task_tag"],"spans":[{"start":7,"end":9,"kind":"task_tag_sigil"}],"diagnostics":[{"severity":"info","code":"incomplete_task_tag","message":"`%o` needs a tag now — `%o:off` writes #off","range":[7,9],"rewrite":{"start":7,"end":9,"replacement":"%o:off","label":"use %o:off"}}]}
{"ok":true,"schema_version":1,"grammar":70,"cursor":9,"replacement":{"start":7,"end":9},"context":"task_tag","initial_selection":"none","candidates":[{"tag":"#agent","name":"agent","origin":"builtin","accelerator":"a","hue":"violet","replacement":"%o:agent","cursor_after":15}]}
{"ok":true,"schema_version":1,"grammar":70,"input":"Review %o:agent #off","body":"Review %o:agent #off","mode":"task","needs":[],"spans":[],"diagnostics":[{"severity":"error","code":"misplaced_task_tag","message":"`%o:agent` stays task text because `#off` follows it — put the tag directive last","range":[7,15],"rewrite":{"start":7,"end":20,"replacement":"#off %o:agent","label":"put %o:agent last"}}]}
```

The spans are `task_tag_sigil` and `task_tag`. [Tag diagnostics](../capture.md#tags)
include `incomplete_task_tag`, `tag_not_configured`, `tag_bob_owned`,
`retired_agent_marker`, `retired_agent_tag`, `misplaced_task_tag`, `tag_conflict` (clock or
agent group), and `task_tag_not_applicable` (`@work:prep %o:off`).

### SASE block recipes

`%sase:<machine>` matches `agents.machines` case-insensitively or returns
`unknown_sase_machine`. The payload excludes the name and one space.
`#`, `%`, `+` and `{` start payloads directly. The `sase_machine` span has
`hue` except for `auto` (including draft `@auto`). Refusals include
`capacity_pacing_off`, `capacity_pacing_excluded` and `config_invalid`.

Preview and save report `machine` per selection. `existing_sase_block.machine`
gives the prior name. Only [automatic picks](../agents.md#capacity-pacing)
add `machine_pick`.

```json
{
  "machine": "apollo",
  "machine_pick": {
    "source": "auto",
    "reason": "room",
    "hue": "orange",
    "summary": "auto · 40% free"
  }
}
```

`reason` is `room`, `queue` (all full), `unchecked` (previews
promise another check, saves warn) or [`waiting`](../agents.md#pacing-waits)
(`machine: "auto"`, no `hue`).

`capture-parse` emits `sase_block_payload` spans for opaque payload lines
(zero-width on blank lines) and `directive` spans for `%sase:` / `%sase!` /
unfinished `%sase`, using zero-based half-open UTF-8 byte offsets excluding
markers, structural indentation, and fence delimiters. `sase_payload_source`
gives `marker_start`, `marker_end`, `line_start`, `structural_prefix`, and
`line_ending` to rebuild multiline payloads without re-parsing. Below, the
`directive` span is `[12,18)`;
[client fixtures](https://github.com/bobs-org/bob-cli/blob/master/tests/fixtures/capture_sase/parse.json)
also cover a recipe line, indented CRLF fence, and unfinished draft.

```bash
bob capture-parse -f json -- '@work Draft %sase: 🧪 #plan'
```

```json
{
  "schema_version": 1,
  "grammar": 70,
  "input": "@work Draft %sase: 🧪 #plan",
  "mode": "task",
  "route": "work",
  "spans": [
    {
      "start": 19,
      "end": 29,
      "kind": "sase_block_payload",
      "sase_payload_source": {
        "line_start": 0,
        "structural_prefix": "",
        "line_ending": "",
        "marker_start": 12,
        "marker_end": 18
      }
    }
  ]
}
```

`capture-complete` returns empty inside a payload or before a recipe line's
marker; `capture-rewrite` leaves recipe bytes unchanged. Without multiple
machines, `%sa` on an eligible task triggers `expand_sase_directive`:

```bash
bob capture-rewrite --cursor 27 -f json -- 'Fix @work:demo %o:agent %sa'
bob capture-complete --cursor 27 -f json -- 'Fix @work:demo %o:agent %sa'
```

The rewrite replaces `[24,27)` with `\n  %sase: ` (`cursor` 34), matching the
`%sase:` completion row (`directive` `[27,33)`, zero-width `sase_block_payload`
`[34,34)`). Beneath the task, `%sa` expands in place (adding missing
indentation) and `- %sa` replaces the bullet prefix too. For resolved
`@route+id`, `capture --dry-run -f json` returns `inferred_route` and
`existing_sase_block` (`absent`, `present`, or `invalid`); an empty `%sase:`
preloads it. `task_blocks` reports exact [recipe edits](../capture.md#sase-recipes);
only `%sase!` clears.

### Machine menu {#machine-menu}

With multiple `agents.machines`, `%sa` completes to `\n  %sase:` (or missing
indentation plus `%sase:` beneath the task) with a `continuation`. Text
immediately after `:` completes as `sase_machine`; only the default gets
`default`.

```json
{"context":"sase_machine","replacement":{"start":15,"end":15},"candidates":[
  {"name":"athena","label":"home server","detail":"default · home server","default":true,"hue":"blue","accelerator":"t","replacement":"athena ","cursor_after":22},
  {"name":"apollo","label":"rendezvous server","detail":"rendezvous server","hue":"orange","accelerator":"p","replacement":"apollo ","cursor_after":22}]}
```

Live [capacity cache](../agents.md#capacity-cache) readings append
` · <headline>` to `detail` (read-only, never fetching).

With an existing space, `replacement` is the bare name.
`cursor_after` always follows the space.
`initial_selection: "none"` means Return submits instead of accepting a row.

An `%o:a` proposal can carry `auto_apply.lead`, a second edit that opens this
menu. Offsets are UTF-8 bytes: `insert_at` into the draft with the tag row
applied, `cursor_after` into the draft with `insertion` inserted too.

```json
{"text":"%sase:","insert_at":17,"insertion":"\n  %sase:","cursor_after":26,"continuation":{"cursor":26,"next_missing_field":false},"footer_hint":"⏎ default · ⌫ keep %o:agent"}
```

On an existing task it adds `requires: {"existing_sase_block":"absent"}`:
apply the lead only when the settled preview reports that
`existing_sase_block.state`. The [capture guide](../capture.md#machine-menu)
says when Bob proposes it.

With [capacity pacing](../agents.md#capacity-pacing) on, the last candidate is
`auto`, without `hue` or `accelerator`:

```json
{"name":"auto","label":"Bob picks by free capacity","detail":"picks apollo · 40% free","replacement":"auto ","cursor_after":20}
```

The lead and `%sa` rewrite can then carry
[`fill`](../capture.md#machine-fill).

### Relation labels

`capture-complete` lists `relation_label` rows with `label`, `key`,
`replacement`, `hide_replacement` and optional `count`, `inverse`,
`description` or `undescribed`. Typed rows lead (`typed`, `existing`,
`hidden`). Only exact keys reveal hidden labels. `hidden_count` counts all.

New labels set `needs_description` and may suggest `did_you_mean`.
`||` sets top-level `one_off: true`, skipping the
[description check](../task-relations.md#rv11-describing-a-label).
Otherwise missing descriptions exit 2 with `code: "relation_label_undescribed"`,
`label`, optional one-based `item` and UTF-8 byte `span`.
`relation_updates[]` may include `label_description`.

[Close-after labels](../task-relations.md#25-close-after-labels) set `closes_after`
on `capture-parse` spans and `capture-complete` candidates. The picker shows
`relation_close_after.message`. Capture and relate previews use
`relation_updates[].close_after_message`.

Labels that hold agents add [`agent_wait`](../task-relations.md#new-links) and
`holds_agent`. [`agent_starts[]`](../task-relations.md#agent-starts) lists the
agents that completions start.

Capture and relate return one [`close_after`](../task-relations.md#close-after-command)
per batch (`closed[]`, `held[]`, `message`), omitted when both lists are empty.

### Album reports {#album-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob albums list` | `-f json` | Albums, groups, walks, issues, catalogs, track reports, `root_album`, `walk_by_effective`/`walk_by_origin`, `slices[]`/`roots[]`, `album_tracks_v1`/`album_subtracks_v1`/`album_choice_descriptions_v1`/`album_field_descriptions_v1`/`album_track_numbers_v1`/`record_batch_v1`/`album_choice_rules_v1`/`album_area_field_v1`/`root_albums_v1`/[`album_root_field_v1`](../records.md#root-fields)/[`prose_albums_v1`](../records.md#the-prose-object)/[`prose_align_v1`](../records.md#aligning-sections-with-headings) | `schema_version: 1` | [Albums](../records.md#albums) |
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
| `bob records tidy` | `-f json` | Tidied notes, nesting/restamp/removal counts, transaction results | `schema_version: 1` | [Tidying record Notes](../records.md#tidying-record-notes) |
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
| `bob projects cancel`, `reopen` | `-f json`; `-d` previews | `project`, `cascade`/`restore`, `pomodoro_links_removed`, `dependents_unblocked`, `write_images`, `commit`, `warnings`, `refusal`, `error`, [`agent_todo`](../task-todos.md#confirm) | `schema_version: 1` | [Project cancellation](../projects.md#cancelling-a-project) |

Capture may include `project_note.parent_catalog` (`path`, `action`) when the
parent catalog changes. Dry runs set `dry_run: true`.

### Task log reports {#task-log-reports}

| Command | Flag | Shape | Version | Contract |
| --- | --- | --- | --- | --- |
| `bob logs list` | `-f json` | Schedule/work/rotten/cancel/gap phrase catalog, matching, frecency, exclusions, warnings; `recency_precision`=`minute`; `last_used`=minute/date | `schema_version: 1` | [Log Recall](../log-recall.md) |

### Dependencies and plain links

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

Draft-local references (`&-` / `&^id` and the `*`, `~`, `~~` forms)
report `draft_ref` (`{"kind":"previous"}` or
`{"kind":"anchor","block_id":…}`) on `dependencies[]`,
`blocked_tasks[]`, and `relations[]`, plus `resolved_item` (zero-based
item), `resolved_text`, and `resolved_span` (the target's `^id` / `:id`
token, or its title text for an unnamed `&-` target). A title span covers the
title only, without a list bullet, checkbox, `@route`, or `%` directive. When
the target is an item that links or edits one existing task, `resolved_text`
is that task's locator, `route:id`, because the draft holds no title. The vault
locator fields are omitted on draft entries, and the sigil's existing
span kind is joined by a `draft_ref` span over the `-` / `^id` tail.
Refusals surface as inline diagnostics (`local_ref_no_previous`,
`local_ref_not_a_task`, `local_ref_ambiguous_previous`,
`local_ref_unknown`, `local_ref_ambiguous`,
`duplicate_capture_block_id`, `local_ref_self`,
`local_dependency_cycle`); `&:id` and `&^note:id` carry a rewrite to
`&^id` when the draft names it.

In a sealed project-note item, a modifier on a first-level task bullet
belongs to that task. It stays in the same flat arrays in source order,
with no `dependency_target` and no `dependency_target` need, because the
item itself owns nothing. Two optional zero-based fields index the item's
`sub_bullets`:

| Field | Meaning |
| --- | --- |
| `owner_sub_bullet` | The task bullet that owns this modifier. Omitted when the item owns it |
| `resolved_sub_bullet` | The task bullet, inside `resolved_item`, that a draft-local reference names. Omitted when it names the item itself, such as a project's `^prj` |

`resolved_text` and `resolved_span` then describe that bullet: its ID, or its
title without markers. A `duplicate_capture_block_id` diagnostic also covers
two items that create the same project note. A modifier on any other child
line reports `misplaced_project_relationship` over its own range.

A task bullet that ends up blocked is never linked or offered. The project's
`project_note.task_link_guards[]` reports it as
`{"block_id", "reasons", "promoted", "detail"}`, and `task_links[]` lists only
links that were written. What its task bullets' relationships did is reported
on the project's one item, in the same arrays an ordinary task uses:
`dependency_updates[]`, `relation_updates[]`, `relation_cancels[]`,
`relation_completes[]`, `merges[]`, `relation_label_hides[]`, and the rest.

Contract:
[Relationships on a new project's tasks](../capture.md#project-task-relationships).

### Unresolved block links {#unresolved-block-links}

`bob capture -f json`, with or without `--dry-run`, adds one entry to the
top-level `warnings[]` for each distinct `[[note#^id]]` typed in the draft whose
note or block ID does not exist once the capture settles:

```json
{
  "code": "unresolved_block_link",
  "message": "[[mac_inbox#^add-card]] finds nothing. Did you mean [[sase_bob#^add-card]]?"
}
```

`message` is ready to show. Entries follow draft order, and the capture still
succeeds. In a draft with several items the warning belongs to the batch, not to
an entry of `captures[]`. A draft without broken links gets no entry, so its
JSON is unchanged.

Contract: [Block links that find nothing](../capture.md#unresolved-block-links).

### Draft-local references {#draft-local-refs}

All four sigils accept draft-local targets, recognized only where the
matching vault locators already are (leading and trailing modifier runs
of parent task lines and eligible child tails), with the same
`[[wikilink]]`, `` `code` ``, and backslash-escape rules.
`&-` (plus `*-`, `~-[|label]`, `~~-[|label]`) targets the previous task
item, or on a new project's task bullet the task bullet above it. `&^id` (plus `*^id`, `~^id[|label]`, `~~^id[|label]`) targets the
one draft task carrying that explicit `^id` or `:id`, earlier or later in
the draft. A bare `&^` (`*^`, `~^`, `~~^`) stays an incomplete modifier
that narrows completion to draft rows and refuses submit. `&-foo` stays
an ordinary partial search query, and `~/path`, `~5m`, and `~~strike~~`
keep their literal guards. `!-` and `!^id` refuse: a completion cannot
target a task created in the same capture.

A standalone task with no inline `@route` may take a trailing `^id`
(`Sketch the panel ^sketch`), keeping its `@@route` or inbox routing. A
lone `^` stays prose and `\^id` stays literal; `^prj` is reserved.

`capture-parse` resolves every reference to its target item and reports
`draft_ref`, `resolved_item`, `resolved_text`, and `resolved_span` (plus
`resolved_sub_bullet` for a new project's task), with
a `draft_ref` span over the `-` / `^id` tail and one diagnostic per
refusal. `bob capture` and `--dry-run` wire draft refs in both
directions: referenced tasks mint their `^id` at birth, and the
committed files are byte-identical to the matching explicit locators.
On a wired edge, the prerequisite or relation-update entry gains
`in_draft: true` with the zero-based `draft_item`, and the human
preview reads `· this capture` instead of the note locator. A `*` that blocks
a task in the same capture reports it on the `dependency_updates[]` row with
`role: "blocked_task"`:

| Field | Meaning |
| --- | --- |
| `dependent_in_draft` | `true` when the blocked task belongs to this capture. Omitted when false |
| `dependent_draft_item` | The blocked task's zero-based draft item. Omitted unless `dependent_in_draft` is `true` |

An item's `task_line` and `preview_rows[]` are the settled block: a task that
another item waits on already shows its `🧱 **BLOCKS:**` row and its final
status.

A forward-blocked `:id` item reports `link_guard` with reason
`local_dependency`, no `pomodoro_link_destination`, and any Ready
prerequisite that rose in `link_guard.promoted`.

Contract: [Dependencies within one capture](../capture.md#dependencies-within-one-capture).

### Draft-aware capture completion {#draft-aware-completion}

Pass `-D`/`--draft-candidates` to `capture-complete` to prepend rows from
the current capture draft to `task_dependency`, `blocked_task`, `relation_to`,
and `relation_from` results. These rows have `group: "in_draft"`, a
`task_ref` such as `draft:2`, `requires_block_id: false`, and
`in_draft: {item, relation}`. `item` is one-based; `relation` is
`previous`, `above`, or `below`. Rows are ordered previous, nearest earlier,
then later tasks. Named targets insert `&^id`, `*^id`, `~^id`, or
`~~^id`; an unnamed previous target inserts the `-` spelling.

A new project's task bullet is a row too. Its `task_ref` adds the one-based
bullet, as in `draft:2.3`; treat the whole key as opaque. `in_draft.item` is
then the project's item, and `route` is the project's new note. With the cursor
on such a bullet, `owner` is that bullet: `kind: "new_task"`, the new note as
`route`, and the bullet's `text`. Where a project line can own no relationship,
`owner` is null and every row is disabled.

An unnamed target other than the previous task needs two `draft_edits`
(add `^id`, insert reference). Apply them from highest to lowest original
byte offset. The row
includes `final_cursor` and `action_summary`. Bob verifies the edited target
and avoids IDs used in the note, draft or dangling references. Duplicate
relationships, cycles, blocking a finished task or an ineligible target
produce an empty `replacement`, a `disabled_reason` and none of those three fields.

Without `-D`, bare sigils list vault candidates. Explicit `&^`, `*^`, `~^`
or `~~^` queries return only single-edit draft rows. Shell completion
omits multi-edit rows.
With `-C`, `-D` adds no rows to `&`, `~`, or `~~`.
Unexpanded `%t` templates never receive two-edit rows.

`-D` also prepends rows to `wikilink_task` (`((`). They share the keys above
and add the ones a link needs:

| Key | On | Meaning |
| --- | --- | --- |
| `replacement` | Every row | The plain link, such as `[[home#^call]]`. Empty when disabled |
| `link_target` | Rows whose note has a name | The text before `#^` |
| `block_id` | Named tasks | The ID the task already has; `prj` for a new project |
| `cursor_after` | Named tasks | Caret after the link, in UTF-8 bytes |
| `block_id_suggestions` | Unnamed tasks | The one ID the pick gives the task |
| `draft_edits`, `final_cursor`, `action_summary` | Unnamed tasks | Both edits. The previous task needs them too, because a link has no `-` form |

```json
{
  "replacement": "[[home#^call-bank]]",
  "task_ref": "draft:1",
  "group": "in_draft",
  "requires_block_id": false,
  "in_draft": { "item": 1, "relation": "previous" },
  "text": "Call bank",
  "route": "home",
  "link_target": "home",
  "block_id_suggestions": ["call-bank"],
  "draft_edits": [
    { "start": 15, "end": 15, "replacement": "^call-bank" },
    { "start": 21, "end": 23, "replacement": "[[home#^call-bank]]" }
  ],
  "final_cursor": 50,
  "action_summary": "Inserts [[home#^call-bank]] and names item 1 ^call-bank"
}
```

A disabled row has `disabled_reason` and leaves out `cursor_after`,
`block_id_suggestions`, `draft_edits`, `final_cursor`, and `action_summary`.
`owner` stays null: a link needs no owner. With `-D`, `((^query` returns draft
rows only, still checked against the vault. Without `-D`, or with `-C`, the
response is unchanged. `omitted_closed_tasks` counts vault tasks only.

Contract: [Link to a task in the same capture](../capture.md#draft-task-links).

### Transfer completion

After `>`, optional [`consequence`](../capture.md#capture-complete-transfers) suggests a move, merge or link.
Albums add `continuation` for record selection. Proposed sections have `creates: true`.

`capture-parse` gives sources and destination in `transfer`.
`capture` returns `moves[]` (`task_move`) or `merges[]` (`task_merge`).
Only [`bob task merge`](json-outputs.md#tasks-reconciliation-and-queries)
adds `landing` and `retired`.

### Bank reports {#bank-reports}

`schema_version: 1`; [Bank JSON](../bank.md#json) with `day`/`week`/`quarter`/`iso_year`/`all_time` periods, `-s` `days`, `coverage`/`navigation` (including `flagged`)/`balances[]` ([Closing balances](../bank.md#closing-balances)). Bank rows carry `flag_tasks[]`, `subscription`/`bank_recurring`/`subscription_candidate` with charge dates; `suggestion.source` gains `subscription`; `list` supports `-F` (`filter: "flagged"`); `list`/`report` carry at most one bounded `bank_subscription_album_invalid` warning.
`report -c` adds [`charts`](../bank.md#report-charts) `{version, granularity, buckets[], groups[], categories}` for `week`/`quarter`/`iso_year`/`all_time` periods.
`subscriptions` adds `album`, `totals`, ledger entries, `issues`, `findings[]`.
`flag` returns `{ok, schema_version, dry_run, changed, task, rows[], changes[], write_images[]}` (or `error`; [`agent_todo`](../task-todos.md#confirm) when asking).

### Recurring closes

An open [recurring task](../recurring-tasks.md) in the `!` picker has
`recurring: true`. Recurrence alone leaves the row selectable. When
`!note:id` completes a recurring task, `task_line` describes the closed
occurrence and `task_complete.recurrence` describes the next one.
A configured complete label reports the same object at
`relation_completes[].task_complete.recurrence`.

| Field | Meaning |
| --- | --- |
| `spawn_line` | Markdown task line for the next occurrence |
| `next_start`, `next_scheduled`, `next_due` | New dates, each omitted if absent |
| `still_due` | The first fixed-cadence step landed on or before the close date, so Bob advanced one more time |
| `chain_target`, `minted_ids[]` | Previous occurrence's block ID when linked, and any newly assigned IDs |
| `moved_requirements`, `moved_subtasks`, `moved_drawers[]` | Counts of requirements (including reset copies) and open subtasks transferred, plus names of transferred drawers |

Empty `minted_ids` and `moved_drawers` arrays are omitted. Ordinary closes
and `already_done` results omit `recurrence`. An unsupported or undated rule aborts
the batch with exit 2 and `recurring_rule_unsupported` or `recurring_undated`.

### Session edits and successor offers

Per-item session payloads are unversioned:

| Operation | Payload |
| --- | --- |
| Named task landing | Destination endpoint `merged: {before, after, added}` when the destination gains the task's type; `task_theme` is omitted unless an explicit type marker reports its result or a MEET landing changes the task's type |
| `=/` split | `kind: "pomodoro_split"`, with `pomodoro_split: {path, entry_line, before, after, base, created, stayed_links}`; `created[]` contains `type`, `line`, `name`, and `moved_links` |
| `=*` merge | `kind: "pomodoro_merge"`, with `pomodoro_merge: {path, entry_line, before, after, source_role, explicit?, absorbed}`; `source_role` is `current`, `next_up`, or `named`, `explicit` is the equivalent fully named token when an implied choice round-trips, and `absorbed[]` contains `name`, `role` (`named` or `next`), `from_line`, `moved_lines`, and `dropped_duplicates` |
| `-T/--took` | The `!note:id` item includes a [`took` receipt](#took-receipts) only when the flag is present. |
| Dry-run `!note:id` close | Additive per-item `past_record` offer on dry runs only; omitted on commit. See [`past_record` offer](#past-record-offer) |

[Split](../capture.md#splitting-a-merged-pomodoro) and
[merge](../capture.md#merging-pomodoros) also return batch `pomodoro_blocks`.

#### Took receipts {#took-receipts}

Only `bob capture -T/--took` adds `took`, on the one `!note:id` item:

`{answer, outcome: "recorded"|"skipped", row?: {line, name, window, minutes, clock: "on"|"off"}, source: {line, name?, removed}, disposition: "moved"|"consumed"|"joined", joined?: {name?, window}}`

`answer` is the flag value as typed. Only a recorded session has a `row`.
Answer `0` is `"skipped"`, and its `disposition` is `"joined"` when the link
moved into the running Pomodoro `joined` names.
`source.removed` is true when that close emptied its placeholder.

Refusals:

| `code` | Exit | Extra |
| --- | --- | --- |
| `took_needs_close` | 2 (usage) | none |
| `took_ambiguous` | 1 | none |
| `took_not_applicable` | 1 | `reason` from eligibility (`running_session`, `no_placeholder_link`, `duplicate_link`, `event_task`, `recurring`, `checklist`, `not_today`, `canceled`, `not_task`) |
| `pomodoro_past_windows_changed` | 1 | none; `--expect-past-windows` mismatch for the Took window |
| `took_zero_changed` | 1 | none; `--expect-took-zero` mismatch for answer `0` |

See [Recording a past Pomodoro with -T/--took](../capture.md#recording-a-past-pomodoro-with-took).

#### `past_record` offer {#past-record-offer}

Every whole-item `!note:id` dry run carries a per-item `past_record`
offer; commits omit it. When the close is ineligible the offer is
`{supported: true, eligible: false, reason}` with `reason` from the same
list as `took_not_applicable`. When eligible it is the full slot table:

`{supported, eligible: true, task: {path, block_id, title}, source: {line, name?, siblings}, name, clock: "on"|"off", hue, as_of: "HHMM", default: {slot: 0, n: 1, answer}, slots[], zero: {disposition, label, guard?}, ribbon: {before?, after?}}`

`task.title` is the closed task's display text. `source` is the placeholder
headline, with the count of `siblings` beside the closed link. `name` is the
row the record would file (the task's effective type, else the placeholder
name). `hue` is the object theme pills carry. `as_of` is the current time.
`default` is the 5-minute choice of the first slot. A refused choice still
fills `answer`, so check its `verdict`. `ribbon` holds the Gap Note offer's
neighbour beads around the default window.

`zero` says what answer `0` does, with the `label` to show. Pass its opaque
`guard` to `--expect-took-zero` to refuse if that has changed. Older
versions send no `zero`; `0` then consumes the link.

Slots run `ending now`,
[before a running timer](../capture.md#took-slots-around-a-running-timer),
`after the last session` (only when the tail differs), then open middle gaps
newest first; at most 6, each with `n = 1…9`. A slot is
`{key, kind: "now"|"before_running"|"after_last"|"gap", label, edge: "HHMM",
rounded, gap?: {start, end, minutes, note?}, options[]}`. `rounded` is the
minutes from now to the slot edge. Gap slots answer with clock pins, and
`gap.note` is any Gap Note's excerpt.

An option is
`{n, minutes, verdict: "ok"|"trim"|"refuse", answer?, window?, manual?,
trim?: {name, minutes}, code?, message?}`. `minutes` is the window's true
length, which can be shorter than `5N` when the tail cuts the run. `ok`
commits at once; `trim` takes time from the session it names and commits
only on a second press of the same digit (`message` has the copy);
`refuse` carries only `message` and the planner's `code`, if any. `manual`
is an `x=` draft that records the same window without the link, for the
failure chip; it is absent when that `x=` would refuse. Clients treat any
option that is not `ok`, and any annotated slot, as dirty.

Every `ok`/`trim` answer and `manual` draft dry-runs to the same window
(`took.row.window` with `-T`). Every `refuse` option's raw answer refuses.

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
task status changes, or newly tagged `#agent` (`required: true`).
Each has `key`, 1-based `n`, before/after status, `answer`, and
`outcome` (`pending`/`kept`/`moved`). Only nonempty candidates add `destinations`.
Dry runs include these fields. See [Inbox routing](../capture.md#routing-inbox-tasks-out).

### Reference jobs

An eligible URL that would queue a job needs a named parent or capture returns
[`ref_parent_required`](../capture.md#saving-links-to-your-reading-queue).
Previews omit `ref.job` even with `placement: "queued"`.
`ref.listen: true` records `%l`. For podcasts, audiobooks and videos,
`ref.listen_hint` explains why the [job](../ref-jobs.md) skips narration.

### Mail-close results

Guarded Gmail Task closes add `mail_close` (`digest`, `verb`, card copy,
`confirm`, uncapped `tasks[]`). Real runs need a
matching `-C, --mail-close DIGEST`. See
[Confirming email-task closes](../capture.md#confirming-email-task-closes).

### Question results

[`question_filed`](../questions.md#drafts) reports the action and form,
including in previews. [`question_declined`](../questions.md#draft-decline) reports the
action and the answer of a question that closes without a record. If an answer would remain unfiled, the preview
returns `question_close`. Submitting that draft fails with
`question_answer_required` and includes `question_close`. Both `question_close` and
`question_filed` have [`decline_edit`](../questions.md#draft-edit), a change to the draft
or null.
In `task_blocks`, the answer line carries `answer.text`. Other lines
omit `answer`.

### Agent TODO results

Arming a task with a TODO adds [`agent_todo`](../task-todos.md#confirm) to dry
runs and to refusals without `-A, --agent-todos DIGEST`.

### Agent handoff results

Every success has [`agent_handoff`](../agents.md#today-capture). See also
[`agent_home_required`](../capture.md#agent-homes).

### Similar-task draft results

`bob capture-related -f json -- DRAFT` returns `items[]` for task/record-creating
items; `index` is the draft position. Templates and drafts creating neither
return `items: []`.

| Field | Wire representation |
| --- | --- |
| `range` | Half-open `{start, end}` UTF-8 byte offsets |
| `route_range` | Destination-token range; optional |
| `discard_range` | Removal range with separator; omitted with children |
| `marker_at` | Action-marker UTF-8 byte offset |
| `matches[].matched_ranges` | Half-open UTF-8 byte pairs in `title` |
| `matches[].band` | `same_title`, `possible_duplicate`, `similar`, `closed_duplicate`, or `hold` |
| `matches[].actions`, `matches[].default_action` | Available actions and default |
| `matches[].replacements` | For ID'd rows; ID-less use `requires_block_id`/`block_id_suggestions` |
| `matches[].scope` + record fields | Records (`scope: "record"`): type, stem, status/fields, `add_to` |
| `matches[].marks` | Open-task [agent mark](../task-link-marks.md#capture-panel); omitted when empty |
| `linked` | Keys already referenced, with link kind |

Drafts omit scores; [capture-related](../capture.md#bob-capture-related)
defines actions, eligibility, and errors.

### Task-type tag teaching {#task-type-tag-teaching}

A new-task edge `#<name>` that names a [task tag](../capture.md#tags) is
refused as a task type, and both JSON interfaces offer an inline `%o:` fix. The
marker stays a type marker.

`bob capture-parse -f json` reports the refusal as a `type_not_configured`
diagnostic whose `rewrite` replaces the whole marker token:

```bash
bob capture-parse -f json -- 'Fix it #hide'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"input":"Fix it #hide","body":"Fix it","mode":"task","needs":[],"spans":[{"start":7,"end":12,"kind":"task_type"}],"diagnostics":[{"severity":"error","code":"type_not_configured","message":"`#hide` is a tag, not a task type — write `%o:hide`","range":[7,12],"rewrite":{"start":7,"end":12,"replacement":"%o:hide","label":"use %o:hide"}}]}
```

`bob capture-complete -f json` gives the refused `task_type` row an optional
`rewrite` object with `replacement` (`%o:hide`, plus any trailing separator
space), absolute `cursor_after`, `label` (`use %o:hide`), and the same `message`.
Only a new-task `type_not_configured` row that names a catalog tag has it; shell
completion never inserts a refused row.

```bash
bob capture-complete -c 12 -f json -- 'Fix it #hide'
```

```text { .no-copy title="Output (selected fields)" }
{"ok":true,"schema_version":1,"grammar":70,"cursor":12,"replacement":{"start":7,"end":12},"context":"task_type","subject":"new","candidates":[{"replacement":"#hide","cursor_after":12,"name":"HIDE","key":"hide","effect":"set","refused":"type_not_configured","rewrite":{"replacement":"%o:hide","cursor_after":14,"label":"use %o:hide","message":"`#hide` is a tag, not a task type — write `%o:hide`"}}]}
```

See [Tags](../capture.md#tags),
[Tag expansion](../capture.md#tag-expansion), and
[Capture completion](../capture.md#bob-capture-complete).

## Related

- [JSON outputs](json-outputs.md) — other machine-readable envelopes.
- [Capture](../capture.md) — capture contracts.
- [Capture completion](../capture.md#bob-capture-complete) — `task_type` teaching rows.
- [Capture syntax](capture-syntax.md) — capture tokens.
- [CLI reference](cli/index.md) — exact command flags.

