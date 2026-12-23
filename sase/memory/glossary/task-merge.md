---
keyword: Task Merge
title: Task Merge
summary: Fold source tasks into a target task, drawer, or note section,
  retiring each source as a cancelled tombstone, except a reading sent to a section,
  which is only linked. Distinct from a Merged Pomodoro.
---

# Task Merge

aka merge, merged into

Task Merge folds one or more source tasks into a target task, one of its drawers, or a
note section through `bob task merge`, capture's `>` or `<`, or the configured
`merged into` relation. Into a task, each source becomes one req (`- [ ]`) with its
notes copied beneath it. Into a drawer or section, the source's notes are copied under
a title bullet. An ordinary source is retired as a cancelled tombstone that keeps
its notes. A [[reference-task]] sent to a note section is not retired: it stays open,
and the section gets one link to its reference. Dependent tasks and affected links are
repaired, and a retired source records the target in its `🪢 LINKS: merged into` line.
See `docs/task-merge.md` for the contract and edge cases. This task-outline operation is
distinct from a [[merged-pomodoro]], which combines work sessions.
