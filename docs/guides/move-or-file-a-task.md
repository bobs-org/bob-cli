---
title: "Move or file a task from Obsidian"
description: "Press Ctrl+Shift+M to move a task to another note, or to turn it into a note under a heading, in a notebook, or on a record."
tags:
  - Obsidian
---

# Move or file a task from Obsidian

Some tasks belong in another note. Others turn out to be an idea or a fact, and fit
better as a note under a heading. `Ctrl+Shift+M` does both, starting from the task
under the cursor.

## Before you start

Turn on **Bob Navigation Hotkeys**. That is all a move needs, on desktop or mobile.

Filing a task as a note runs `bob`, so it also needs the desktop app, **Bob Ledger
Tools**, and a current `bob`. The note can go in an area, a project, a notebook, a prose
note, or a record.

## 1. Open the picker

Put the cursor on an open task and press `Ctrl+Shift+M`. **Send task to…** opens. To
send several tasks, type a count first: `3 Ctrl+Shift+M` takes this task and the next
three.

## 2. Say where it goes

| You type | Enter does this |
| --- | --- |
| `sase` | Moves the task to `sase`, where it stays a task |
| `#ideas` | Files it as a note under `## Ideas` in this note |
| `sase#ideas` | Files it under `## Ideas` in `sase` |
| `dev_ideas` | Adds a note to that notebook |
| `question/disk` | Adds a note to that record |
| `sase+upg` | Merges it into that task |

Three rules cover the rest:

- **Enter does what the highlighted row says.** Moves are listed first, under **Stays a
  task**. Every other place is under **Becomes a note**.
- **`#` or Tab looks inside the highlighted note,** and `+` lists its tasks. In an empty
  box, `#` means this note. A full name beats the highlight, so `dev#` always means `dev`.
- **Esc, or Backspace in an empty box, goes back one step.** Esc on the first screen
  closes the picker.

A heading that isn't there yet gets a **new section** row, and Enter creates it. Lowercase
text becomes Title Case, so `#future work` makes `## Future Work`. If you type a capital,
your spelling is kept: `#iOS` makes `## iOS`. When your text is close to an
existing heading, that heading comes first.

## 3. Press Enter

A move happens at once. Before a filing, a strip under the rows shows what `bob` will
write. You don't have to wait for it.

Enter asks once more, and says why, when there is something to know first. For example,
you are filing two or more tasks, or an agent working on the task would stop.

Filing "Try the noodle place" with `#ideas` writes this:

```markdown
## Ideas

- Try the noodle place
	- Ada says the broth is best
	- Closed on Mondays
```

The cursor lands on the new note. The original task is canceled, keeps its own notes, and
links to its new home, so older links to it still work. A reading task is only linked, and
stays open.

## 4. Take it back

After a filing, click **Undo** in the notice. It restores every note that `bob` changed,
or tells you which one has changed since. `Ctrl+O` only takes the cursor back to the
original task.

## If it goes wrong

- **The rows under "Becomes a note" are dimmed.** The group says what is missing, such as
  a newer `bob`. Moves still work.
- **Bob refuses.** The picker stays open with the reason, and nothing was written. A
  repeating task can't be filed. A task that others wait on can't become a note, but you
  can merge it into another task.
- **The note isn't listed.** Records appear once you type part of their name. Daily notes,
  reference notes, and closed projects never do.
- **The picker says the result is unknown.** Bob ran out of time and may have written.
  Look at the note before you try again.

## Related

- [Send task to…](../reference/plugins/send-task.md) — every row, key, and question
- [Move open tasks between notes](../task-move.md)
- [Merge tasks into a task, drawer, or section](../task-merge.md)
- [Capture `>` transfer](../reference/capture-syntax.md#transfer) — the same places, typed
- [Run the morning review walk](run-morning-review.md)
