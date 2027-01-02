---
keyword: Idea Note
aliases:
  - "ideas note"
summary: >-
  The companion note of an area or project that holds its parked tasks (open, Blocked,
  with a priority) while keeping the owner as their home.
origin: requested
scope: project
---

The second note of a large [[area-note]] or [[project-note]] that holds the owner's
**parked** tasks: open, top-level tasks that are Blocked and carry one valid priority
(P1–P4). For example, `sase.md` names `sase_ideas.md` with
`idea_note: "[[sase_ideas]]"`, and the idea note points back with `parent: "[[sase]]"`
and carries only `type: "[[idea_note]]"`. Reading follows the idea note's `parent:` so a
removed key never orphans tasks, while moving requires both links to agree — without the
owner's key, nothing moves.

It is storage, never a home. Its tasks still belong to the owner for [[task-type]],
clock (`offclock`, `offclock_types`), [[root-parent]], Stats, `task_refresh`, and
project blocking, cancel, reopen, and open-task counts; the Ready cap still counts only
the owner's main note. Both notes share one block-ID space. [[capture]] targets the
owner (`@sase_ideas`, `bob task move`, and `bob ref reparent` into an idea note are
refused), `@owner+id` and `owner:id` find a task in either note, and pickers and walks
label parked tasks `owner › ideas`.

`bob ideas sync` (run every 15 minutes by `bob tick` with `--settle 10m` on the moving
machine, or run by hand) is the only automatic mover; `bob ideas enable` and `disable`
(and the `=` settings editor's **Idea note** row) turn a pair on or off. It places each
top-level task whole by what it is now, never by which gesture changed it, and groups
the idea note under `## Tasks` into `### Due today` and each occupied priority heading,
sorted soonest first. A task goes home when it is no longer Blocked, loses its priority,
or closes. One already in the idea note that is Ready, scheduled for today, and not
stamped fresh today stays under `Due today` until it is answered or the day ends.
`^prj`, recurring, `#agent`, and `#ref` tasks never move there.

The owner's [[area-card]] or [[project-card]] shows an Ideas row linking to the note
with open counts for each occupied priority level (and `due` when tasks wait in
`Due today`), and the idea note gets a small `IDEAS` [[property-card]] with a link back
to its owner, the open total, the same counts, and the next scheduled date after today.

Not a [[notebook]], which holds note bullets and never holds tasks, and not a `done/`
archive, which holds closed ones (closed tasks go home before `bob task archive` moves
them). See `docs/idea-notes.md` and [[decisions:idea-notes-share-one-home]].
