---
title: "Why the vault syncs through git"
description: "What git sync guarantees for the Bob vault, what it costs, and what happens when two machines change the same thing."
search:
  boost: 2
tags:
  - CLI
  - macOS
---

# Why the vault syncs through git

This concept explains why each machine keeps a full Markdown vault and reconciles it through git.

Every machine holds the same vault: plain Markdown files, with commits recording each change. A sync cycle commits local work, fetches the shared history, reconciles copies through fast-forward or merge, and pushes the result. The useful properties of this design are history, coordination with maintenance writers, and bounded recovery. History shows who changed what and lets any host re-read or repair an earlier state. Coordination comes from sharing one maintenance lock on each host, so background sync, nightly maintenance, task-status writes, and reference scans never mutate the vault concurrently. Recovery is bounded: notes merge task by task, and a change that cannot be kept is recorded, copied, and shown until you decide about it.

Git does not provide real-time collaborative editing or a lock across all hosts. Two editors on two machines can diverge, and reconciliation happens on the next cycle, not keystroke by keystroke. The shared maintenance lock serializes cooperating operations on one host; it does not imply that editors or remote machines share it. That delay is the price of plain files: every host can keep working offline, and the next cycle brings their edits together.

## When two machines change the same note

Sync compares the note as it was with both new versions, block by block. A block is a task with its children, a paragraph, a heading, or a property. Edits to different tasks, or to different parts of one task, are all kept. Counts and other generated lines are worked out again, so they never get in the way. Most overlaps end there, and you never hear of them.

Some cannot: two rewordings of one line, or a deletion on one side and an edit on the other. Then one version stays in the note, and the other is **set aside** as a conflict. Bob does not pick a winner for good. It records the exact text, saves a complete copy under `_conflicts/`, and asks you.

## Why a conflict stays red

A notice you see once is easy to miss, and a missed one is a lost task. So a conflict stays visible in Obsidian and in the Mac menu bar until you have answered it, or until the change is back in the note by any route. Putting a lost task back takes one key.

An alarm is only worth heeding when it is rare. A task that you took out yourself, and that nothing links to, raises none. It waits quietly under Recently removed for two weeks. Copies under `_conflicts/` never appear as live work, because vault walkers, the Tasks query, and Dataview all skip that directory. Agents can read the list but not answer it, since what was set aside is your work.

A merge that Bob cannot finish at all halts sync. A halted cycle stops before it changes the vault again, and that shows in red too, even when nothing is in conflict. The runbook has the steps. Never rewrite synced history to clear the vault: no reset-hard, no force-push, no take-ours-or-theirs shortcut.

## One writer instead of two

The best conflict is the one that never happens. Most came from servers that edited a note while you had it open on the Mac: an agent that claimed a task, or a new reference that added its reading task. A server can leave such a change in a queue instead. The Mac makes it during its next sync, on top of the note as it is by then. Until it does, every machine already counts the change as made, so no task is claimed or added twice.

This costs a delay while the Mac sleeps, and you turn it on yourself. Other commands on a server still write notes directly and rely on the merge.

## References ride the same vault

Reference creation fits the synchronized vault, and annotation ownership stays separate. The host that renders a reference files it under the same locks and commits, so the note travels through sync like any other vault change. Its reading task belongs in one of your own notes, so a server queues that when the queue is on. Annotation sync remains the Mac's full scan: one writer owns highlights, while every host can produce references. Keeping those two responsibilities distinct is why intake and annotation have separate runbooks even though both end up as files in the same repository.

## Related

- [Your first Bob day](../start/first-bob-day.md) — sync the vault after a day of work.
- [Tasks and lanes](tasks-and-lanes.md) — why quarantined copies never become tasks.
- [Understand Bob](index.md) — the eight nouns and where sync fits.
- [How Bob fits together](how-bob-fits-together.md) — which surfaces write the vault.
- [Resolve a sync conflict](../guides/resolve-vault-conflict-copy.md) — put back what was set aside.
- [Bob vault Git sync runbook](../vault-git-sync.md) — the behavioral authority for triggers, conflicts, and recovery.
