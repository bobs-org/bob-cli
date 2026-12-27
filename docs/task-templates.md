# Task templates

A task template is a named [capture](capture.md) draft in the config. It
stands for the tasks you create again and again: last night's summary, the
week review and the summary it waits for, the rent. Its dates are filled in
when it is used. A task that already exists is left out, so using a template
twice adds nothing twice.

This page is the contract. The config block is read by
`src/native/config/task_templates.rs`. Everything else is in
`src/native/task_templates/`. Drafts are read by capture's own parsers, never
by a second one. The commands on this page only read.

```bash
bob templates                    # the templates, and what each would add today
bob templates show week-review   # one of them, as a draft for bob capture
bob templates check              # what is wrong with any of them
```

## The config block

`task_templates` is a list in [Bob's config](reference/configuration.md).

```yaml
task_templates:
  - id: week-review
    name: Week review
    key: w
    draft: |
      Summarize {last-week.sunday} ^day-{last-week.sunday}

      Write the {last-week} review ^week-{last-week} &^day-{last-week.sunday}

      @@gtd_daily
```

| Key | Value |
| --- | --- |
| `id` | The name that commands take: lowercase letters, digits and hyphens. Required, and unique. |
| `name` | The name that people read, on one line. Defaults to `id`. |
| `key` | One letter that picks the template in a list. Unique, and never `q` or `e`. Optional. |
| `draft` | A capture draft that only creates tasks. Required. |

An entry that breaks one of these rules warns and is skipped, and the others
keep working. An unknown key warns and is ignored. Nothing works while
`task_templates` is not a list or the file is not YAML.

## Date names

One word in single braces is a date name. These are all of them, as they read
on Monday 2026-12-28:

| Name | Text |
| --- | --- |
| `{today}`, `{yesterday}`, `{tomorrow}` | `2026-12-28`, `2026-12-27`, `2026-12-29` |
| `{this-week}`, `{last-week}` | `2026-W53`, `2026-W52` |
| `{last-week.sunday}` | `2026-12-27`. Any weekday works, for this week too. |
| `{this-quarter}`, `{last-quarter}` | `2026-Q4`, `2026-Q3` |
| `{last-quarter.last-week}` | `2026-W39`, the final week of that quarter |
| `{last-quarter.last-week.sunday}` | `2026-09-27`. Any weekday works. |
| `{this-year}`, `{last-year}` | `2026`, `2025` |

Weeks, quarters and years are those of [period notes](periods.md), so a
template and `bob periods brief` mean the same days. Today is Bob's local
date, which `BOB_NOW` can pin.

Any other word in single braces is a mistake, such as `{last_week}`. Braces
around something else, such as `{ x }` or `{"a": 1}`, are text. Double braces
such as `{{ bead_id }}` belong to recipes and are copied byte for byte.

## What exists already

A block ID with a date in it means once. For each task, Bob looks for the ID in
the note the task goes to, and in the archive which that note's `done_tasks`
property names. Upper and lower case count as the same.

| Bob finds | The task | A link to it, such as `~^id` |
| --- | --- | --- |
| Nothing | Is added | Stays |
| An open task | Is left out | Becomes `~note:id`, the task that exists |
| A closed task, or any task in the archive | Is left out | Goes away: there is nothing to wait for |
| Something that is not a task | Can't be added, and nor can the rest of the template | |

A task without a block ID is new every time.

## The draft

`bob templates show` prints the template as it would be added now, and
`bob capture` accepts that text as it is. With every task there, the draft is
empty.

Only whole tasks are cut. If the rest would then mean something else, `show`
refuses with `draft_not_separable`. That can't happen when each task starts on
its own line and a blank line separates it from the next.

A task whose draft names no note goes to capture's inbox, `mac_inbox.md`.
`--into NOTE` sends those tasks to another note at the top of the vault. Tasks
that name a note keep it.

## What check refuses

`list` and `check` read every template. `show` applies the same rules to the
one it prints.

| Code | The template |
| --- | --- |
| `not_a_new_task` | Does something other than create a task: closes or edits one, writes a note, a record or a project, changes a Pomodoro, or uses `%t` or `%c`. |
| `marker_in_title` | Has a word that starts with `^`, `~`, `&`, `@` or `%` and would end up in a title. Capture reads `Pay ^rent @home` that way; write `Pay @home^rent`. |
| `previous_task_link` | Links to the task before with `-`. Once that one exists, `-` would mean another task. |
| `agent_without_home`, `agent_without_id` | Has an `#agent` task with no note outside the inboxes, or with no block ID. |
| `unknown_date_name` | Has a word in single braces that is no date. |
| `duplicate_id` | Gives two of its tasks the same block ID in one note. |
| `id_not_a_task` | Uses a block ID that the note has on something else. The message names the line. |
| `note_unreadable` | Names a note that can't be read. |
| `into_not_a_home` | Is sent to a note that capture can't write. |

Anything else that capture refuses is refused with capture's own code, or
`draft_invalid`.

One rule only warns. `id_without_date` means that a block ID is the same every
day, so the task can be added only once, ever.

`bob templates check` exits 1 when a template is refused or an entry is
skipped, and 0 when there are only warnings about templates.

## JSON

Every command takes `-f json` and prints `schema_version: 1`.

`list` prints `ok`, `today`, `warnings` (mistakes in the config block) and
`templates`. Each template has:

| Field | Value |
| --- | --- |
| `id`, `name`, `key` | From the config. `key` can be `null`. |
| `agents` | Whether any of its tasks starts an agent. |
| `problems`, `warnings` | `{code, line, message}` rows. `line` is a line of `draft` in the config, or `null`. Nothing can be added while `problems` has a row. |
| `tasks` | The tasks in draft order. Empty when the draft can't be read. |

Each task has:

| Field | Value |
| --- | --- |
| `title`, `block_id` | `block_id` can be `null`. |
| `route`, `path` | The note, as capture names it and as a path in the vault. Both are `null` when the draft names no note. |
| `archive` | The path of the note's archive, or `null`. |
| `state` | `missing`, `open`, `closed`, `archived`, or `always` for a task without a block ID. `missing` and `always` tasks are added. |
| `waits_for` | `{label, title, route, block_id}` rows: the tasks that have to finish first, by `&` or by a label in [`relations.agent_wait_labels`](reference/configuration.md#relations). |

`check` prints the same with `clean`, which is `false` when it exits 1.

`show` prints one `template` in place of `templates`. It has the same fields,
and also:

| Field | Value |
| --- | --- |
| `draft` | The text to capture. Empty when every task exists. |
| `missing` | How many tasks the draft adds. |
| `spans` | The spans that `bob capture-parse` reports for the draft. |
| `open` | `{path, block_id}` of the last task that exists, or `null`. |

A failure prints `{ok, code, error}`. `template_refused` adds `problems`. The
other codes are `template_unknown`, which exits 2, and `config_invalid`.
