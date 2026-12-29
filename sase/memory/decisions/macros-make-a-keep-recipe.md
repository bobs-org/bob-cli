---
keyword: Macros Make A Keep Recipe
summary: >-
  In a Keep note without `##`, a macro right after the typed `#+name` still makes a
  `sase` block and starts no agent; every block from Keep names its machine, by default
  the `agents.writer` row.
aliases:
  - Keep recipe without double hash
  - Keep default machine
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** How `bob gkeep list`, `pull` and `sync` read a Keep note's tags and write
its `sase` block: `src/native/gkeep/tags.rs` and `src/native/gkeep/route.rs`.

**Claim.**

1. **A macro right after the `#+name` starts a recipe, as `##` does.** "Right after" means
   in the unbroken row of `#words` that follows the first typed `#+name` on its line. The
   note is then split like one with `##`.
2. **Only `##` asks for an agent.** Such a task has no `#agent`, and a sync ignores its
   note.
3. **Labels alone make no recipe.** They join one that the typed text started.
4. **Without `##`, only a `#@machine` that counts is a tag.** One in prose is text and
   asks nothing. Two that count are still `two_machines`.
5. **Every block from Keep names its machine,** with `##` or without. It is the
   `#@machine`, or else the `agents.machines` row that `agents.writer` names. With no such
   row the fence stays bare. An empty recipe without a `#@machine` writes no block.
6. **Reports say what the note names.** The route's `machine` stays `null` for a note
   that names none.

**Why.** Bryan typed `#+sase #beau #grill #plan` to keep a recipe for later. The pull filed
the macros as a bullet and again on the `🏷` row, and he had to build the block by hand.
Nothing starts from a block without `#agent`, so reading one too many costs little.
Rejected alternatives:

- **Take only the macros, and leave the prose after them as notes.** Adding the label `#`
  to the same note would then split it in another place.
- **Let any macro in the note count.** `#plan` in a sentence would cut the task short.
- **Let macro labels start a recipe too.** `errands` on a link would turn a clip into a
  task.
- **Hardcode `athena`,** or add a setting for it. Either could disagree with
  `agents.writer`.
- **Name the machine only without `##`.** The same recipe would look different by how it
  was filed.

**Cost.** `Buy screws #+dev #errands` files a block with `#errands`, because Bob knows only
the shape of a macro. A block keeps the machine it was written with when the writer changes.

**Evidence.** `plan:202612/keep_macros_without_double_hash.md` (bead `bob-cli-1ag`,
`label_only = no`, `name_machine = all`, `record_rule = yes`);
`a_macro_right_after_the_project_starts_a_recipe` in `src/native/gkeep/tags.rs`;
`macros_after_the_project_file_a_recipe` in `tests/gkeep_pull_routes.rs`; `docs/gkeep.md`.

**Reopens when.** Ordinary hashtags after a `#+name` keep turning into blocks, or Bryan
moves the writer and wants filed blocks to follow it.

Supersedes in part [[decisions:keep-notes-launch-one-agent]]: claim 2, that a pull obeys
`#+name` alone. Every claim of [[decisions:double-hash-launches-a-keep-note]] stands. The
block follows [[decisions:task-owned-sase-blocks]], and its default owner is the one in
[[decisions:machine-owns-agent-request]].
