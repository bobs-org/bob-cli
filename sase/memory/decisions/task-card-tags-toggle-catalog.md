---
aka:
  - task card tags
  - existing task tags
  - tags stage
summary: The Task Card toggles the capture `%o` catalog on existing tasks with `g`, batches, and a tristate mixed-row cycle.
---

# Task Card Tags Toggle the `%o` Catalog on Existing Tasks

*Requested · project*

**Applies to.** bob-cli, bob-plugins, and Bob Mac Capture.

**Claim.** The Task Card opens its Tags stage with `g`. The stage edits only the
closed, ordered catalog used by capture's `%o:` directive. It stages any number of
tag changes and commits one guarded line edit; counted and Task Link batches are in
scope. Grouped tags behave like radio buttons, and a mixed batch cycles some → all →
none → leave as is. The line contract preserves unrelated bytes, refuses Bob-owned
tag edits and tags found only inside links or fields, and is pinned by vectors shared
by Rust and JavaScript. The Task Card may add `#hide` to Next and WIP tasks with a
warning that hidden tasks skip their daily lane review. Project sync ownership of
`#hide` on an open `^prj` task or a scheduled task in a dated project takes precedence
and disables that edit.

**Why.** The catalog already gives capture one source of truth for tag names, groups,
and reserved spellings. Existing tasks need that same vocabulary to correct drift
without free-form tags or another writer. `g` is mnemonic and stays local to the card;
batch support follows the card's counted-target contract; tristate cycling lets a
mixed row return to leave-as-is. A warning explains the consequence of `#hide` while
preserving the user's choice wherever sync does not own the tag.

**Rejected alternatives.**

- **`o` as the card key.** It borrows a capture sigil instead of using the approved
  card-local mnemonic `g`.
- **Single-task-only editing.** It breaks the Task Card's counted-target model.
- **A two-state mixed-row toggle.** It cannot return the row to leave-as-is.
- **Refusing `#hide` on Next or WIP.** The card can state that the task leaves its
  daily review lane, while the user retains the explicit choice.
- **Free-form names or a separate catalog.** They would reintroduce spelling drift
  and split catalog ownership.

**Cost.** The Rust contract and JavaScript twin must keep their shared byte vectors in
parity. The card must show the consequence of hiding a task and respect the project
sync writer's ownership rules.

**Reopens when.** The `%o` catalog or writer-ownership rules change, the Task Card no
longer supports counted targets, or Bryan wants the Tags key or mixed-row cycle to
change.

**Evidence.** `plan:202612/task_card_tags.md`; phase bead `bob-cli-106.2`; the Rust
contract `src/native/task_line_tags.rs` and `tests/fixtures/task_line_tags/vectors.json`.
