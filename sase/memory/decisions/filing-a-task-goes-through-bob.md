---
keyword: Filing A Task Goes Through Bob
summary: >-
  On Ctrl+Shift+M a move stays in the plugin and is instant; every other destination goes
  through `bob task merge`. Filing parks the review, and new destinations rank after moves.
aliases:
  - send task to
  - file a task as a note
  - moves stay in the plugin
metadata:
  status: superseded-in-part
  superseded_by: decisions:demote-moves-merge-retires
  decided: 2026-12-25
---

**Applies to.** **Send task to…** (Ctrl+Shift+M) in bob-navigation-hotkeys; the
`taskMerge` API in bob-ledger-tools; `bob task merge` in bob-cli, whose planner capture
`>` shares.

**Claim.**

1. **Moves stay in the plugin.** Sending a task to an area or open project keeps it a task.
   The plugin writes that itself, at once, on desktop and mobile, and never waits for bob.
2. **Every other destination goes through `bob task merge`.** That covers sections,
   notebooks, prose notes, records, tasks, and drawers. The plugin never works out where a
   bullet goes, whether bob would refuse, or what else changes. It shows bob's dry run and
   asks bob to write.
3. **Filing follows the task and parks the review,** as
   [[decisions:task-move-never-advances-the-walk]] says for a move. A reading that was only
   linked is still due, so the walk comes back to it.
4. **New destinations rank after moves.** For any typed name that matches a move, the top
   row and what Enter does stay as they were. A new kind of destination joins below.

**Why.** Bryan asked for Ctrl+Shift+M to do what capture `>` does, above all to turn a task
into a note under a heading. `bob task merge` already reached every one of those places,
and capture shares its planner, so one fix repairs both. Moves are common and must stay
instant; filing is occasional and can take a second or two. Rejected alternatives:

- **Writing the filing in the plugin.** Each note type has its own placement rules, in
  [[decisions:notebook-routes-write-notes]], [[decisions:prose-notes-are-owned-prose]], and
  [[decisions:record-section-bullets-select-record-h2s]]. A second copy would drift.
- **Sending moves through bob too.** [[decisions:reference-parent-is-projected-eagerly]]
  already rejected that: it breaks unsaved buffers and counted moves, and adds a wait.
- **A new `bob task transfer` command.** Capture would then have a second engine to agree
  with.
- **One ranked list of moves and notes.** In a test of 155 name prefixes against the vault,
  it changed the top match for 13. Listing notes after moves changed none.
- **Pinning "this note" at the top.** It would change what Enter does today.

**Cost.** Filing needs the desktop app and a bob with the new report fields; the plugin
looks for the fields, not a version. It waits for a dry run and a write. Undo runs in the
plugin after bob has written, so it depends on bob naming every file that it changes.

**Reopens when.** Filing becomes common enough that the wait grates (then make bob faster
first), or moves and merges come to share one engine.

**Evidence.** Approved plan `plan:202612/send_task_from_obsidian_1.md` (epic
`bob-cli-16l.1`, `enter = file_and_follow`, `other_notes = current`);
`research:202612/ctrl_shift_m_send_task/ctrl_shift_m_send_task__final.md`; bob-cli
`2b756907c` and `daa7b9073`; bob-plugins `58dc6912`, `ca80a023`, `e177fc86`, `e8c9a948`,
and `a84da0da`; `docs/task-merge.md`.

[[decisions:demote-moves-merge-retires]] adds one exception to claim 2.
On a task destination, Alt+Enter sends a single task through
`bob task demote --into`. Enter still uses `bob task merge`.
