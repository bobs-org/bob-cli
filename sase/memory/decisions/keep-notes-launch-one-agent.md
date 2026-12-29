---
keyword: Keep Notes Launch One Agent
summary: A Google Keep note whose tags #sase and #+name sit together starts one agent, ever; only the agents.writer host hands it over, receipts in the vault decide, and title marks only display.
aliases:
  - Keep tag rules
  - tag group
  - receipts decide, marks display
metadata:
  status: superseded-in-part
  decided: 2026-12-23
  superseded_by:
    - decisions:double-hash-launches-a-keep-note
    - decisions:macros-make-a-keep-recipe
---

**Applies to.** `bob gkeep sync`, `pull`, `list`, `status` and `doctor` in bob-cli, the
import records in `.bob/gkeep/imports/`, and how `bob vault-sync` merges those records.

**Claim.**

1. **Tags count as a group.** `#sase`, `#+name` and `#@machine` are tags only as whole
   words. The text before the group is the task and the text after it is the recipe,
   copied exactly. Tags that sit apart ask on the note's title instead of launching. A
   real Keep label counts wherever it is.
2. **A pull obeys `#+name` alone.** It files the task in that area or project note.
   Without `#sase` no tag starts anything, and a bad name never blocks an import.
3. **One note starts one agent, ever.** An edit after the handoff becomes a `· revised`
   task without `#agent`. Running it again is a redo in Obsidian.
4. **Only the `agents.writer` host hands notes over,** never an agent, and only a note
   that nobody edited for two minutes. Shared, pinned, archived and already imported notes
   never launch, not even when named with `-i`.
5. **Receipts decide, marks only display.** The receipt with the block ID is written
   before the task, and every machine asks it and the task how far a note has got. Marks
   are stripped before a title is read. A mark without a receipt holds the note. Bob
   writes each mark once and never puts back one that Bryan removed.
6. **A pull clears what an agent has and never imports it.** It archives and does not
   delete.
7. **Receipts are Bob's own records.** When two machines settle one interrupted run,
   vault-sync merges their receipts itself: the finished one wins, and Bryan is not asked.

**Why.** Bryan wanted to start agents from his phone and see there what became of them. A
launch cannot be taken back, so everything that might launch twice, or by accident, had
to lose. Rejected alternatives:

- **Launch when both tags are anywhere in the note.** A note about these tags would launch.
- **Take the text right after `#+name` as the recipe.** With the tags in another order,
  `#sase` would end up in the recipe.
- **Only stamp the note, and keep no task.** The agent works from a Bob task, and a title
  can be edited, copied or lost.
- **Let any machine hand notes over.** Two hosts could file one note twice before their
  vaults meet, as in [[decisions:machine-owns-agent-request]].
- **Trash launched notes.** Bryan chose the archive, where a mistake costs nothing.
- **A second setting for the default machine.** It could disagree with `agents.writer`.

**Cost.** Typing to a running agent takes about 15 minutes. A note that was handed over by
mistake can only be stopped in Obsidian. A copy of a marked note stays in Keep until it is
imported by name. A note's text and pictures reach the project's bead, and some are public.

**Evidence.** `plan:202612/keep_notes_launch_agents.md` (epic `bob-cli-15g.1`,
`clear_notes = archive`, `public_notes = same`, `record_rules = yes`);
`research:202612/keep_notes_launch_agents/keep_notes_launch_agents__final.md`; bob-cli
`b66363e4b`, `2eb7e66f9`, `d7ea36970`, `886620596` and `4d991f3b2`; the two-machine drill in
`tests/cli/gkeep_drill.rs`; `docs/gkeep.md`.

**Reopens when.** Bryan wants a note to run again from the phone, Keep notes in some
projects must not launch, or title edits get in the way of typing.

The task and its recipe follow [[decisions:task-owned-sase-blocks]].

Superseded in part by [[decisions:double-hash-launches-a-keep-note]]: `##` replaces `#sase`, and tags no longer count as a group. The first `#+name` splits the note, and an unclear `##` asks. Claims 3 to 7 stay, and so does the rest of claim 2.

Superseded in part by [[decisions:macros-make-a-keep-recipe]]: claim 2 is retired in part. A pull no longer obeys `#+name` alone, because a macro right after it makes a `sase` block. It still starts nothing.
