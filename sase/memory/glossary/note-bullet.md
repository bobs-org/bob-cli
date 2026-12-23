---
keyword: Note Bullet
aliases:
  - task note
  - loose note
  - drawer note
---

A plain list item that holds authored prose: the unit Bob calls a note. Under a `#task`
it is the remainder of the one task-anatomy classifier: any list item that is not a
nested `#task` subtask, a [[task-requirement]], a [[task-drawer]] header, a managed link
line (Depends-On, BLOCKS, MOVED, [[task-relation]] LINKS or LINKED FROM, legacy
Sub-projects), the answer bullet of a [[question-task]] (its details are notes), a
[[gmail-task]] wire (a direct link-only bullet to a saved mail note), a managed log header
(Cancel, Schedule, Work, Rotten, Reopen) or any row beneath one, or a checkbox nested in
note content. A [[notebook]]'s body is note bullets too.

**Home.** Under a task, a note bullet sits in a drawer, under a req (it stays with that
req), under another note bullet, or directly under the task only while the task owns no
req; those loose notes are the task's implicit Notes. A task's first req scoops its
loose notes into a `- **Notes**` drawer born with them, and `bob task tidy` files later
drift; a drifted note is still a note bullet. A `^prj` task keeps its notes in the
project note's `## Notes` section.

**Content.** Any inline Markdown, links, and [[task-link]]s (a [[task-split]] stub left
in a note's place stays a note bullet), a `[created::]` stamp, a trailing `^id`, and
nested note bullets. A note added after its task exists leads with
`*YYYY-MM-DD HH:MM* — ` unless it lands in the minute the task's `created_at` records,
and a note written with the task does not. A checkbox or
numbered item beneath it is an ordinary checklist or list, never a req.
[[event-task]] description bullets are note bullets. A note bullet never carries
`#task`.

**Record projections.** A record note bullet whose marker line carries the whole tag
#hide stays in its source [[record-note]] and is omitted, with its indented subtree,
from stored album tracks and reading editions. Bob counts hidden roots; checkboxes and
#task rows remain visible, and a note subtree containing a task stays visible intact.
This rule covers record notes, not task or notebook note bullets.

**Display.** Inside a task block, Obsidian's default dot belongs to note bullets alone;
every other row wears its own mark (checkbox, req diamond, drawer tray, answer A, link and
log glyphs, the log-row tick). The dot means every Bob writer treats the line as a note, so
an unrecognized row keeps it. Plugins off, a note bullet is an ordinary Markdown list
item. See `docs/task-anatomy.md` and [[decisions:task-block-anatomy]].
