# Task templates

A task template is a named [capture](capture.md) draft in the config. It
stands for the tasks you create again and again: last night's summary, the
week review and the summary it waits for, the rent. Its dates are filled in
when it is used. A task that already exists is left out, so using a template
twice adds nothing twice. This is `bob templates add week-review`:

```text
✓ Week review · added 2 · starts 2 agents
     ＋ Summarize 2026-12-27       gtd_daily
     ＋ Draft the 2026-W52 review  gtd_daily · starts after Summarize 2026-12-27
     🍅 linked under GTD
```

The next `bob templates add week-review` changes nothing:

```text
✓ Week review · already added
     ✓  Summarize 2026-12-27       gtd_daily
     ✓  Draft the 2026-W52 review  gtd_daily · starts after Summarize 2026-12-27
```

This page is the contract. The config block is read by
`src/native/config/task_templates.rs`. Everything else is in
`src/native/task_templates/`. Drafts are read by capture's own parsers, never
by a second one, and capture writes what they add.

```bash
bob templates                    # the templates, and what each would add today
bob templates add week-review    # add what is missing
bob templates show week-review   # the same, as a draft for bob capture
bob templates check              # what is wrong with any of them
```

Only `add` writes.

## Set one up

1. Write the tasks as a capture draft, and try it with
   `bob capture --dry-run`.
2. Give each task that should exist once a block ID with a date name in it,
   such as `^rent-{today}`. Use the period the task is about: a summary of
   yesterday is `^day-{yesterday}`.
3. Put the draft in the config under an `id` and a `name`, as below.
4. Run `bob templates check`, then `bob templates add ID --dry-run`.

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

A requirement or note under a task can end in [its own block
ID](task-split.md#block-ids). These rows go with their task. While the task
exists, they are left out with it and nobody looks for them. When the task is
added, no other line of the note may have the same ID. So give each row's ID a
date too:

```text
Take a walk ^walk-{today}
- [ ] Stretch first ^stretch-{today}
```

## The draft

`bob templates show` prints the template as it would be added now, and
`bob capture` accepts that text as it is. With every task there, the draft is
empty.

Only whole tasks are cut. If the rest would then mean something else, `show`
and `add` refuse with `draft_not_separable`. That can't happen when each task
starts on its own line and a blank line separates it from the next.

A task whose draft names no note goes to capture's inbox, `mac_inbox.md`.
`--into NOTE` sends those tasks to another note at the top of the vault. Tasks
that name a note keep it.

## Adding

`bob templates add ID` captures the draft that `show` prints. It is a normal
capture: the tasks get their recipes and links, and a task that starts an
agent is [linked in today's note](agents.md#today).

- **All or nothing.** The draft is one write. If any part of it fails, every
  note stays as it was.
- **Nothing to add is a success.** It says `already added` and exits 0.
- **Two presses at the same moment add one set.** The second waits for the
  first, and then finds its tasks.
- **A note that changes during the write** makes Bob plan once more, from the
  note as it is now. If it changes again, `add` fails with `note_changed`.
- **Agents can't start agents.** While an agent runs the command, a template
  that would tag a task `#agent` is refused with `agent_request_refused`.
- **A task that starts an agent can't have an unfinished
  [TODO](task-todos.md).** Capture would ask about it first, and `add` has
  nobody to ask.

`--into NOTE` works as it does for `show`. `--dry-run` says what would be
added, writes nothing, and fails where the write would be refused.

## Templates and `%t`

Both save typing, and neither knows about the other.

| | Task template | [`%t`](capture.md#bulk-templates) |
| --- | --- | --- |
| Makes | The same tasks for each date | One shape for many rows |
| Is filled from | The date | The rows you type under it |
| Lives in | The config, on every computer | The draft. Each computer keeps its [recent ones](capture.md#saved-templates). |
| Used twice | Adds nothing the second time | Adds the rows again |

A task template can't use `%t`.

## What check refuses

`list` and `check` read every template. `show` and `add` apply the same rules
to the one they use.

| Code | The template |
| --- | --- |
| `not_a_new_task` | Does something other than create a task: closes or edits one, writes a note, a record or a project, changes a Pomodoro, or uses `%t` or `%c`. |
| `marker_in_title` | Has a word that starts with `^`, `~`, `&`, `@` or `%` and would end up in a title. Capture reads `Pay ^rent @home` that way; write `Pay @home^rent`. |
| `previous_task_link` | Links to the task before with `-`. Once that one exists, `-` would mean another task. |
| `agent_without_home`, `agent_without_id` | Has an `#agent` task with no note outside the inboxes, or with no block ID. |
| `unknown_date_name` | Has a word in single braces that is no date. |
| `duplicate_id` | Gives two of its tasks the same block ID in one note. |
| `id_not_a_task` | Uses a block ID that the note has on something else. The message names the line. |
| `block_id_in_use` | Has a requirement or note whose block ID is taken, by another row of the template or by a line of the note. The message names that line. |
| `note_unreadable` | Names a note that can't be read. |
| `into_not_a_home` | Is sent to a note that capture can't write. |

Anything else that capture refuses is refused with capture's own code, or
`draft_invalid`.

One rule only warns. `id_without_date` means that the block ID of a task, or of
a row under it, is the same every day, so the task can be added only once, ever.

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
| `agent` | Whether adding the task starts an agent. |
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

`add` prints `ok`, `today`, `warnings` (mistakes in the config block, then
what capture warned about) and:

| Field | Value |
| --- | --- |
| `dry_run` | Whether this was a dry run, which only says what would happen. |
| `template` | Its `id`, `name`, `key` and `agents`. |
| `added` | The tasks it added, with the fields above. `path` is always set, and `state` is `open`. In a dry run `state` is still `missing` or `always`. |
| `existing` | The tasks that were there already. |
| `dropped_links` | Links left out because their task is finished: `{title, block_id, link, to}`. The first two name the added task, `link` is the marker as the template has it, and `to` is the finished task's `{title, block_id, state}`. |
| `open` | `{path, block_id}` of the template's last task that exists now, or `null`. |

A failure prints `{ok, code, error}` and has written nothing.

| Code | Reason |
| --- | --- |
| `template_refused` | A rule above. `problems` has the rows. |
| `template_unknown` | No template has this ID. Exits 2. |
| `config_invalid` | The config can't be read. |
| `note_changed` | A note changed during both tries of `add`. |
| `lock_busy` | Another `add` was still writing after ten seconds. |
| `agent_request_refused`, `agent_todo_confirmation_required` | See [Adding](#adding). |
| `capture_failed`, or another code of `bob capture` | Capture refused the draft, or a file could not be written. |
