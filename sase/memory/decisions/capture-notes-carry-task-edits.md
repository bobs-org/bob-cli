---
keyword: Capture Notes Carry Task Edits
aliases:
  - notes beside a tag
  - tag with notes capture
  - recipe with notes capture
summary: >-
  One `@route+id` item may tag a task or edit its recipe and file notes for it,
  writing exactly what two items would or nothing; grammar 59.
metadata:
  status: superseded-in-part
  decided: 2026-12-23
  superseded_by: decisions:agent-tasks-land-in-today
---

**Applies to.** bob-cli Capture parsing, completion, preview, and commit; Bob Mac Capture remains a thin client ([[decisions:mac-capture-is-a-thin-client]]).

**Claim.** An item that files notes on an explicit, open `@route+id` task may also carry `%o:<tag>`, one SASE recipe edit (`%sase:`, `%sase:<machine>`, `%sase!`, or a child fence), or both. The notes may take any shape such an item already takes: a same-line note, bullets, requirements, a drawer, clipboard notes, a `#type`, or a `&`/`*`/`~` link. Bob writes exactly what two items would, the edit first and then the notes, in one atomic write; if any part refuses, nothing is written. The tag belongs to the task, never to the note text.

The item stays a note: its mode and kind are `sub_bullet`, and `task_edit` describes the edit. `agent` is still the only tag that shares an item with a recipe, and a recipe still takes one task, while a tag may take a run of targets. Without notes the item stays the marker-only edit it was, and empty bullets are not notes. Completion never picks a machine or adds ` %sase:` for a same-line note, because released Mac builds read that note as a new task.

**Why.** Bryan tagged a task `%o:agent` and typed two bullets of context for the agent beneath it. Capture refused the draft, though its two halves were each valid and could only mean one thing. Arming a task and briefing its agent is one thought.

Rejected alternatives:

- **Keep requiring two items.** It repeats the target, splits one thought, and the refusal arrives after the notes are typed.
- **Tag the note text.** A tag on a note line does nothing in Bob, and it would give `%o:` a second meaning.
- **A new sigil for the combined form.** The two existing spellings already read correctly together.

**Cost.** Grammar 59 is a breaking change for one draft: `--clip` beside a marker-only tag now files the clipboard, so its kind changes from `task_tag` to `sub_bullet`. The planner stages two operations for one item, and the result has to keep the pre-edit task line. Clients must take an existing target from Bob's spans, not from an empty body.

**Reopens when.** Tags or recipes are wanted on `@route:id`/`^route:id` links or on closed tasks, or one recipe should go to several targets.

**Evidence.** `plan:202612/notes_carry_task_edits.md`; `docs/capture.md`; `src/native/capture/tests/notes_task_edits.rs` compares one item with two byte for byte.

Supersedes in part [[decisions:capture-tags-existing-tasks]] and [[decisions:capture-edits-sase-blocks]] for the rule that nothing else shares the item. Builds on [[decisions:existing-task-links-carry-notes]].

Superseded in part by [[decisions:agent-tasks-land-in-today]], for a newly added `#agent` only: an item that newly adds `#agent` also links the task into today's note, so it writes that link and the Next lane besides the edit and the notes, and it refuses while the task sits in an inbox. Every other item still writes exactly what two items would.
