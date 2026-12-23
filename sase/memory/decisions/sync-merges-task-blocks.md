---
keyword: Sync Merges Task Blocks
summary: >-
  Vault-sync merges a note both sides changed block by block, audits every merge for missing
  tasks, and journals each change it cannot keep.
aliases:
  - block merge
  - three-way note merge
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** `bob vault-sync` in bob-cli, for every Markdown note in the Bob vault.

**Claim.**

1. **The unit is a block, not a line or a file.** A block is a task with its children, a list
   item, a heading, a property, a fence, or a paragraph. Changes to different blocks are all
   kept, and so are changes to different parts of one task.
2. **Generated rows never conflict.** Count lines are rebuilt from the merged tasks.
3. **A real disagreement keeps one version and records the other.** Competing edits or moves,
   and a deletion against an edit, are set aside one block at a time. The block whose deletion
   was proposed stays.
4. **Unclear ownership refuses the whole note.** The merge never guesses between twins. One
   complete version stays, and each task missing from it is listed.
5. **Every merge is audited,** also those Git made without a conflict. A task that is nowhere
   in the result is recorded even if nothing links to it.
6. **Evidence comes before the commit.** The journal event and the full copy are part of the
   merge commit.

Canvas, Base, binary, and both-added files are still kept or set aside whole.

**Why.** One conflicting hunk used to set aside the whole local note, so unrelated tasks went
with it. In 3 of the 15 logged conflicts the generated count line was the only disagreement.
The old policy dropped 5 task IDs, and lost closes and edits too. The finished merge replayed
46 two-sided merges from the vault's history. All 15 logged conflicts merged with nothing set
aside and kept those 5 IDs, and none of 5,652 expected IDs was dropped or doubled. Rejected
alternatives:

- **`git merge -X theirs`.** It drops conflicting hunks but keeps the rest, which leaves
  half-applied gestures such as a `merged into` link to a task that is gone.
- **A vault-wide `merge=union`.** It keeps both the old and the new version of an edited line.
- **Set aside the whole local note.** This was the old behavior, and what lost the tasks.

**Cost.** Bob owns a merge planner that must follow the task anatomy
([[decisions:task-block-anatomy]]). A new child zone or generated row needs a merge rule and a
fixture.

**Reopens when.** The journal shows a merge that lost or doubled an authored change, or most
conflicts come from notes the merge refuses.

Evidence: approved plan `plan:202612/conflict_recovery.md` (epic `bob-cli-13q.1`,
`conflict_record = yes`); bob-cli `ae59499f8` and `0fc71094b`; the replay counts on bead
`bob-cli-13q.1.2`; bead `bob-cli-130`; `tests/fixtures/vault_block_merge/`;
`docs/vault-git-sync.md` "Conflict policy".
