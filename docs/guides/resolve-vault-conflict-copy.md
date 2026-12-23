---
title: "Resolve a vault-sync conflict copy"
description: "Inspect a vault-sync conflict copy, keep the edits you want, verify, and sync again."
tags:
  - CLI
  - Obsidian
---

# Resolve a vault-sync conflict copy

This guide recovers a change that `bob vault-sync` set aside. Sync merges
notes task by task, so most edits from two machines are both kept. When both
changed the same thing, one version stays in the live note. The other is
saved in a complete copy under `_conflicts/`, and
`_conflicts/sync_conflicts.md` names the task. A halted merge is a different
failure: the command stopped before changing the vault again.

## Before you start

Set `BOB_DIR` to the vault. Have `git` and a pager or diff tool. Do not run
`git reset --hard` or force-push.

## 1. Distinguish a conflict copy from a halted merge

```bash
export BOB_DIR=/path/to/vault
bob conflicts
```

If it lists conflicts, continue below. If it starts with `Sync stopped until
you finish a merge by hand`, skip to [Halted merge](#halted-merge). Confirm there are no leftover conflict
markers in the live tree:

```bash
git -C "$BOB_DIR" status --short
rg -n '<<<<<<<|=======|>>>>>>>' "$BOB_DIR"
```

An empty `rg` result is the expected live tree after a supported auto-resolve.

## 2. Answer each conflict

`bob conflicts` shows each change with its note, its section, and the lines
that differ. Lines with `+` were set aside, and lines with `-` are in the note
instead. Below them are the choices and the command for the default one:

```bash
bob conflicts resolve -i <id>            # the default, which deletes nothing
bob conflicts resolve -i <id> -c keep    # leave the note as it is
```

`restore` makes the change to the note as it is now, so later edits stay. A
choice that replaces or deletes something wants to be seen first. Preview it,
then repeat it with the revision the preview prints:

```bash
bob conflicts resolve -i <id> -c restore -d
bob conflicts resolve -i <id> -c restore -R <revision>
```

After a sync that lost several tasks, preview and restore all the safe ones
together with `-A` in place of `-i`. `bob conflicts undo` takes the last answer
back.

When Bob would have to guess, it offers only `keep` and says why. Compare the
note with the complete file that `Copy:` names, and put the parts you want into
the note. The conflict leaves the list by itself. Do not copy the whole file
back, because that reverts the other machine's work.

Changes from before the list existed are only in `_conflicts/sync_conflicts.md`.
Compare the copy each line names with the note instead. Conflict copies are
committed so they reach the other machines; they stay out of dashboards because
`_conflicts/` is excluded from Bob's walkers.

## 3. Verify and sync

```bash
rg -n '<<<<<<<|=======|>>>>>>>' "$BOB_DIR"
bob vault-sync run --dry-run
bob vault-sync
bob vault-sync status
```

Confirm no conflict markers remain, the dry run exits 0, and the status says
`last_error: none` and lists only the `open_conflicts` you left for later.
Reload Obsidian on each machine after the push lands.

## Halted merge

A halted cycle found the same interrupted merge after it had already aborted
and retried once. Later cycles keep halting until you finish or abort that
merge by hand:

```bash
git -C "$BOB_DIR" status
```

Finish it with `git add` on the resolved paths and `git commit --no-edit`,
or discard it with `git merge --abort`. A later successful `bob vault-sync`
clears the halt fields. Full recovery notes are in
[Halted sync](../vault-git-sync.md#halted-sync).

## If it goes wrong

Unhandled conflicts abort the merge and set `last_error`. Inspect
`git status`, keep the wanted bytes, and follow the halted-merge steps.
Never use `reset --hard`, force-push, or `-X ours` / `-X theirs` to clear
the vault.

## Related

- [Conflicts](../conflicts.md)
- [Bob vault Git sync runbook](../vault-git-sync.md)
- [Sync the vault across machines](sync-vault-across-machines.md)
- [bob vault-sync](../reference/cli/vault-sync.md)
