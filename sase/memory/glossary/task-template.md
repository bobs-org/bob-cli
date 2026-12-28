---
keyword: Task Template
aliases:
  - named template
---

A named [[capture]] draft under `task_templates` in Bob's config. It stands for tasks
you create again and again, such as a week review and the day summary it starts after.
Date names such as `{yesterday}` and `{last-week.sunday}` are filled in when the
template is used.

A block ID with a date in it means once per date: `^day-{yesterday}` exists once per
day. Using the template again adds only what is missing, and a closed or archived task
counts as existing. A task without a block ID is new every time. The tasks can carry
`#agent`, a [[sase-block]] and [[task-relation]]s like any captured task.

Use one with `bob templates add <id>`, Ctrl+T in Obsidian, the Control-T shelf of the
[[capture-panel]], or a [[task-chip]]. `bob templates check` finds mistakes.

Not a `%t` template, which fills one shape from rows you type and is listed under
**Recent templates** on the shelf. Not a Copy card template (`copy.templates`), and not
a [[recipe]]. See `docs/task-templates.md`.
