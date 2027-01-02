---
title: "Keep parked tasks in an idea note"
description: "Move the parked tasks of a big area or project note to a second note, and bring them back."
tags:
  - CLI
  - Obsidian
---

# Keep parked tasks in an idea note

A **parked** task is Blocked and has a priority, P1 to P4. When a note such as
`sase.md` holds dozens of them, this guide moves them to an idea note,
`sase_ideas.md`. They stay `sase` tasks, and Bob moves each one back when it is
unblocked.

## Before you start

- Update Bob and the plugins on every machine that edits or syncs the vault. An
  older Bob does not know that the second note belongs to the first.
- Work on the machine that moves tasks: the one
  [enrolled for the note queue](../vault-git-sync.md#note-queue), usually your
  Mac. Other machines can preview.
- Let [`bob tick`](../reference/cli/tick.md) run there on a schedule. Without it,
  nothing moves until you run `bob ideas sync` yourself.

## 1. Pick a note

```bash
bob ideas
```

```text { .no-copy title="Output" }
No note has an idea note yet.

Without an idea note, 20 or more parked tasks:
  sase  74 parked tasks
  bob  73 parked tasks
```

A note with only a few parked tasks gains little. Turn on one note first and use
it for a week before the next.

## 2. Preview it

```bash
bob ideas enable bob -n
```

The preview lists each task with its priority and ends with a summary:

```text { .no-copy title="Output" }
! dry run for bob: create bob_ideas.md, link the two notes, move 73 tasks (30 notes change); nothing was written
```

Other notes change too, because links to the tasks follow them.

If it says the file name is in use, see [below](#if-it-goes-wrong).

## 3. Turn it on

```bash
bob ideas enable bob
```

Bob creates `bob_ideas.md`, links the two notes, and moves the tasks in one
commit. For a note with 70 parked tasks this takes about 10 seconds.

In Obsidian you can do the same from the note's card: press `=`, choose **Idea
note**, read how many tasks would move, and press `Enter`.

## 4. Check it

```bash
bob ideas check
bob ideas
```

```text { .no-copy title="Output" }
✓ 1 pair: 0 errors, 0 warnings
bob › bob_ideas  P1 2  P2 31  P3 38  P4 2
```

The card of `bob.md` now has a row with the same counts. Click the name to open
the idea note, or a count to open that group.

## What changes day to day

- **Parking a task:** give it a priority as always. It moves once both notes have
  been left alone for 10 minutes, usually within 15 to 25 minutes.
- **Unblocking a task:** it goes home the same way, however it was unblocked.
  Closed and canceled tasks go home too.
- **A task whose date arrives** waits in the idea note under `Due today`. It goes
  home when you answer it, or when the day ends.
- **Capture:** keep using `@bob`. `@bob+some-id` finds the task in either note,
  and `@bob_ideas` is refused.
- **Right now:** run `bob ideas sync`. It does not wait.

Recurring tasks, `#agent` tasks, and reading tasks never move.

## Turn it off

```bash
bob ideas disable bob
```

Every task goes home, and the idea note is deleted unless you wrote something
else in it. Tasks land under `## Tasks`, so they may not be in their old order.
Add `-n` to preview it.

## If it goes wrong

**The file name is in use.** The message says what the other note is. Rename that
note in Obsidian, so its links follow, and run `enable` again. For example,
rename an old `sase_ideas` notebook to `sase_zorg_ideas`. Or choose another name
for the idea note:

```bash
bob ideas enable sase -N sase_parked
```

**Another machine moves tasks.** Run the command on the machine that the message
names.

**A task is in both notes.** You changed it on one machine while another was
moving it. Nothing is lost: `bob ideas check` reports `in_both_notes`, and
[`bob conflicts`](../reference/cli/conflicts.md) has an entry for it.

1. Compare the two copies, and put what you want to keep in one of them.
2. Delete the other copy from its note.
3. Answer the conflict with **Keep it** if it is still open.

The next sync puts the task in the right note.

**The `ideas` step of `bob tick` fails with `too_many_moves`.** More than 25
tasks would move at once, so Bob stopped before writing. Look at them with
`bob ideas sync -n`. If they are right, run `bob ideas sync -m N` with the number
it gives.

## Related

- [Idea notes](../idea-notes.md) — every rule, reason code, and JSON field.
- [The `bob ideas` command](../reference/cli/ideas.md) — exact options.
- [Keep Ready lanes under their cap](keep-ready-under-cap.md)
- [Resolve a sync conflict](resolve-vault-conflict-copy.md)
