---
keyword: Nested Block ID
aliases:
  - local block ID
  - req ID
  - note ID
---

A trailing `^id` on a [[task-requirement]] or [[note-bullet]] under a task
names that row alone. Its owner's ID stays separate. This is an ordinary
Obsidian block ID, so `[[note#^id]]` opens the row. The ID must be unique
across the whole note, ignoring case.

The ID stays with the row through promotion ([[task-split]]), demotion,
moves and switches between requirement and note. Only a clash in another
note calls for a rename. Bob adds a number and repairs links to the moved
row. In a [[task-merge]], the cancelled original keeps the ID.

Bob never assigns an ID to a nested row on its own. Naming the row lets
you link to it. To plan it with a [[task-link]], promote it to a task first.
