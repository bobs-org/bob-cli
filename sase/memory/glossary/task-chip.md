---
keyword: Task Chip
aliases:
  - add chip
---

An inline code span in an Obsidian note that starts with `add:` (or `add[LABEL]:`) and
names one [[task-template]], such as `add: week-review`. It never holds task text
([[decisions:task-chips-name-a-template]]).

The `bob-chips` plugin draws it as a pink ＋ capsule with the number of missing tasks.
`⌘↵` or a click adds them. When every task exists the chip shows ✓, and the same press
opens the last one. ✓ means the tasks exist, not that their work is done. Using a chip
never completes the task it sits on.

Tasks go to the note the template names, or else to the chip's own note. `⌘↵` counts
task chips and [[command-chip]]s together. Shift+Click previews the template, and
`Mod+Shift+Y` makes or edits a chip. It adds nothing on mobile, on a closed task, or in
`mail/`, `ref/`, `ref_history/`, `.bob/` and `_conflicts/` notes.

Not a [[copy-chip]], and not a [[task-link]], which points at one task that exists. See
[Bob Chips](https://bobs-org.github.io/reference/plugins/bob-chips/#task-chips).
