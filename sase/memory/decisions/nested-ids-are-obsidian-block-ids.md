---
keyword: Nested IDs Are Obsidian Block IDs
summary: >-
  A trailing `^id` addresses one nested row. It is unique across the note,
  ignoring case, and gives the row no task status.
metadata:
  status: accepted
  decided: 2026-12-27
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture and the vault.

**Claim.** A [[glossary:nested-block-id]] gives a requirement or note an
address. In `db`, the line `- [ ] Accept an empty file ^empty-input` owns
`^empty-input` even when its task has `^ship`. Promoting the row makes it a
task with that same ID. Only a task can be planned, serve as a dependency
or have a [[glossary:task-relation]]. Demotion preserves the address
([[decisions:demote-moves-merge-retires]]).

**Why.** The same Obsidian link can open the row before and after promotion.
In the link tests, both alternatives (`@id` and `^~id`) opened the top of the
note. The `@` sigil already routes a [[glossary:capture]]
([[decisions:capture-sigils-say-where-what-how]]). A link such as
`[[db#^empty-input]]` names no parent, so two tasks in one note cannot
each have a row called `^empty-input`. Obsidian treats `^QA` and `^qa` as
the same address.

**Cost.** Writers must check live IDs across the note. Capture refuses a
clash. When a split, demotion or task move enters a note that already uses
the ID, Bob adds a numeric suffix and repairs links across the vault.

**Reopens when.** Obsidian can address a row relative to its owning task,
or requirements need their own planning identity.

**Evidence.** The Obsidian link tests in
`research:202612/nested_block_ids/nested_block_ids__final.md`, approved
plan `plan:202612/nested_block_ids.md`, bob-cli `6dd8bd9e7` and `f227f5576`,
bob-plugins `a5cd5c4f` and `e6f1dc98`, and `docs/task-split.md` §Block IDs.
