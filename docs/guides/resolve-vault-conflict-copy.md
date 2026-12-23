---
title: "Resolve a sync conflict"
description: "Put back what vault sync set aside, or leave it out, with one key in Obsidian or from the command line."
tags:
  - CLI
  - macOS
  - Obsidian
---

# Resolve a sync conflict

Vault sync merges notes task by task, so most edits from two machines are both
kept. When both changed the same thing, or a linked task vanished, sync keeps
one version and sets the other aside. This guide puts the change back or leaves
it out. A stopped sync is a different failure with
[its own steps](#halted-merge).

While something is set aside, you see a red `⚠ 1 conflict` chip in the Obsidian
footer, a red banner on the note, and a red badge on Bob in the Mac menu bar.
They stay until you decide.

## Before you start

Turn on **Bob Conflicts** once per machine under **Settings → Community
plugins** in Obsidian. If it is not in the list,
[deploy the plugins](deploy-obsidian-plugins.md) first. Without the plugin, use
[the command line](#without-obsidian).

## 1. Open the conflict

Press `]c` in Vim normal mode, in any note. You can also click the red chip or
run **Bob Conflicts: Open conflicts** from the command palette. From Bob Mac
Capture, press `⇧⌘C` in the panel or choose **Review Conflicts…** in the menu.

Obsidian goes to the place in the note and opens the Conflict Card. Lines with
`+` were set aside. Lines with `−` are in the note now. If the chip reads
`⚠ Sync stopped`, go to [Halted merge](#halted-merge).

## 2. Answer it

| You want to | Press |
| --- | --- |
| Put a lost task back | `Enter` |
| Leave the note as it is | `x` |
| Put back every task that is safe to restore | `a` |
| Take the other version of an edit | `Tab`, look at the lines, then `Enter` |
| Compare the two versions | `e` |

`Enter` makes the highlighted choice. The card never starts on one that replaces
or deletes something.

After an answer the card moves to the next conflict, and after the last one it
closes. Confirm that the chip, the banner, and the badge are gone.

Changed your mind? Press `u` in the card, or `]c` and then `u` after it has
closed. The note reads as it did before, and the conflict is open again.

## 3. Fix by hand what Bob will not guess

Sometimes the card only offers to leave the note as it is, and says why. Press
`e` to see both versions, then type what you want into the note. The conflict
closes by itself once the change is there. Do not copy the whole file from
`_conflicts/` back, because that reverts the other machine's work.

## Find a task that vanished without a conflict

You often take a task out on purpose, so one that nothing links to raises no
alarm. If it was a mistake, press `]c` and then `r`. **Recently removed** has
the tasks of the last 14 days, and `Enter` puts one back.

## Without Obsidian

The command line lists the same conflicts and takes the same answers:

```bash
export BOB_DIR=/path/to/vault
bob conflicts                            # each change, its choices, and its ID
bob conflicts resolve -i <id>            # the default, which deletes nothing
bob conflicts resolve -i <id> -c keep    # leave the note as it is
bob conflicts undo                       # take the last answer back
```

A choice that replaces or deletes something needs a preview first. Repeat it
with the revision that the preview prints:

```bash
bob conflicts resolve -i <id> -c restore -d
bob conflicts resolve -i <id> -c restore -R <revision>
```

To put back every safe task, use `-A` in place of `-i`. The next
`bob vault-sync` publishes your answers. Confirm with `bob vault-sync status`
that `last_error` is `none` and that `open_conflicts` lists only what you left
for later.

## Halted merge

A halted cycle found the same interrupted merge after it had already aborted
and retried once. The chip reads `⚠ Sync stopped`, and `bob conflicts` starts
with `Sync stopped until you finish a merge by hand`. Later cycles keep halting
until you finish or abort that merge:

```bash
git -C "$BOB_DIR" status
```

Finish it with `git add` on the resolved paths and `git commit --no-edit`,
or discard it with `git merge --abort`. A later successful `bob vault-sync`
clears the halt. Full recovery notes are in
[Halted sync](../vault-git-sync.md#halted-sync).

## If it goes wrong

- **The card says that something changed.** A note was saved or synced after the
  card had read the list, so nothing was written. Look at the new list and
  answer again.
- **There is no chip, but a task is missing.** Run `bob conflicts`, then
  `bob conflicts --removed`. Changes from before Bob kept a list are only in
  `_conflicts/sync_conflicts.md`, where each line names its conflict copy.
- **A note has `<<<<<<<` lines.** A merge is unfinished. Follow the steps under
  [Halted merge](#halted-merge).

Never use `reset --hard`, force-push, or `-X ours` / `-X theirs` to clear the
vault.

## Related

- [Bob Conflicts](../reference/plugins/bob-conflicts.md)
- [Conflicts](../conflicts.md)
- [Bob vault Git sync runbook](../vault-git-sync.md)
- [Sync the vault across machines](sync-vault-across-machines.md)
