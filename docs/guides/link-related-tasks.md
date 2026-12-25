---
title: "Link related tasks"
description: "Add a directed, optionally labelled relation between tasks without changing their work state."
tags:
  - CLI
  - Obsidian
  - macOS
---

# Link related tasks

A relation points from the **source** task to the **target**. To link them
without changing status, avoid
[labels that close or merge the source](../reference/configuration.md#relations).

## Choose a direction

- `~note:block-id` makes the captured task link to the named task.
- `~~note:block-id` makes the named task link to the captured task.

For example, capture a follow-up to a task in another note:

```bash
bob capture 'Investigate retry handling ~service:retry-loop|"follow-up of"'
```

Or create a task that an existing task should link to:

```bash
bob capture 'Write the migration note ~~service:retry-loop|"migration note for"'
```

Use `@route+block-id` to add a relation to an existing owner task without
creating a new task:

```bash
bob capture '@bob+retry-investigation ~service:retry-loop|"related to"'
```

Quote the draft in a shell so it passes `~` and `~~` to Bob literally. The
related task needs a block id. For capture syntax and locator rules, see
[Linking tasks with `~` and `~~`](../capture.md#linking-tasks).

## Add a relation in Obsidian or Mac Capture

In the Obsidian Task Card, use **Links to** (`l`) to choose a task the current
task relates to, or **Linked from** (`⇧L`) to choose a task that should relate
to the current one. The linked-from action writes the chosen source task's
`LINKS` line; Bob maintains the target's `LINKED FROM` mirror.

Mac Capture accepts the same `~` and `~~` draft syntax. Choose the task, press
`⌃↩` to open the relation card, then review the label and relation in the
preview before submitting. That is Ctrl+Enter in Obsidian's Links stages too.
See [Capture a task from anywhere on your
Mac](capture-from-your-mac.md) for the panel workflow.

## Add a label

Labels are optional and always describe the relation from the source task's
side. Use `|label` for a one-word label and `|"follow-up of"` for a label with
spaces. `‹verb›ed by` labels and the built-in pairs get inverse wording
on the incoming side; the stored label stays as authored.
`bob relations` shows each label's inverse and what the label means. See the
[relation label rules](../task-relations.md#32-labels).

Bob asks what a new label means before you first use it, so the right one is
easy to pick later. Obsidian and Mac Capture ask as you link. On the command
line, describe the label first. Write one sentence from the source task's
side: "it" is the task that holds the link.

```bash
bob relations describe "builds on" "It starts from the other task's result."
```

Run it again to replace the sentence. For wording you will use only once,
type `||` instead of `|`; that label needs no sentence. See [Describing a
label](../task-relations.md#rv11-describing-a-label).

## What a relation changes

A relation adds an entry to the source's `🪢 **LINKS:**` line. Bob generates
the matching `🪢 **LINKED FROM:**` entry on a writable target, and the live
relation chips show both sides. Reconcile repairs the stored mirror if a
write was skipped or the line was edited.

To block one task on another, [add a prerequisite](add-prerequisites.md).

## Related

- [Task relations](../task-relations.md)
- [See which tasks mention a task](see-task-mentions.md)
- [Capture syntax](../reference/capture-syntax.md#tilde-link)
- [Projects and dependencies](../concepts/projects-and-dependencies.md)
- [Capture a task from anywhere on your Mac](capture-from-your-mac.md)
