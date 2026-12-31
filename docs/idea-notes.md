# Idea notes

An idea note is the second note of a large area or project. It holds the
owner's **parked** tasks: open tasks that are Blocked and have a priority, P1
to P4. The main note then shows only live work.

An idea note is storage, not a home. A task in `sase_ideas.md` is still a
`sase` task.

**What works today.** Bob recognizes idea notes and knows whose tasks they
hold. Nothing moves a task into one yet, and no command turns the feature on.
The sections below marked *Not built yet* fix the rules that work will follow.

## The two links

The owner names its idea note, and the idea note names its owner:

```yaml
# sase.md
---
type: "[[project]]"
parent: "[[dev]]"
idea_note: "[[sase_ideas]]"
---
```

```yaml
# sase_ideas.md
---
parent: "[[sase]]"
type: "[[idea_note]]"
---
```

- **Owner:** an area or a project, open or closed.
- **Type:** `idea_note` must be the only type. A note that is also an area, a
  project, or a notebook keeps the rules of that type and is not an idea note.
- **Key:** `idea_note:` holds one wikilink. A missing, blank, or null key says
  nothing. The key means something only on an area or project.
- **Link forms:** both links resolve like any other note link, so an alias, a
  heading, `.md`, or a folder path is fine.
- **File name:** any name works. `<owner>_ideas` is the convention.

`idea_note` is a reserved record type name, like `notebook`.

## Who owns the tasks

Two rules keep a half-broken pair harmless.

**Reading follows the idea note.** The owner is the area or project that the
idea note's own `parent:` reaches in one step. The owner's key plays no part,
so deleting it never orphans a task. When `parent:` reaches anything else, the
note has no owner.

**Going from the owner to its idea note** follows the key, and never scans the
vault. The key answers only when the note it names has the right type and says
it belongs to that owner. A key that names a notebook finds nothing.

**Moving a task needs a sound pair,** where both links agree.

## What tasks take from the owner

| Fact | Where it comes from |
| --- | --- |
| Home, area, root parent, and color | The owner, through `parent:` |
| Clock (`offclock`, `offclock_types`) | The owner, then the notes above it |
| Default task type (`task_type`) | The owner, then the notes above it |
| Stats by area, project, root, and theme | The owner |
| Review interval (`task_refresh`) | The owner only |

These settings are ignored when they are written in the idea note. An invalid
`task_refresh` on the owner is reported on each task it affects, in the note
where that task sits.

The Ready cap is the exception. It counts tasks by file, so it covers the
owner's main note only, and an idea note has no cap.

## Pair problems

Each `idea_note:` key is one pair. An idea note that no owner names is also
listed, with the owner its `parent:` reaches. A pair without a problem is
**sound**. The first problem that applies is the one reported.

| Code | Meaning |
| --- | --- |
| `owner_kind` | The note with the key, or the idea note's parent, is neither an area nor a project |
| `link_invalid` | The key is not one wikilink |
| `note_missing` | The key names no note |
| `note_ambiguous` | The key matches more than one note |
| `wrong_type` | The key names a note that is not an idea note |
| `two_owners` | More than one area or project names the idea note. Every one of them gets this code |
| `one_way` | The key names an idea note whose owner is another note, or an idea note's owner does not name it |
| `owner_missing` | The idea note has no `parent:` link, or it names no note |
| `owner_ambiguous` | The idea note's `parent:` matches more than one note |

A second idea note with the same owner is `one_way`. The first pair stays
sound.

## Where a task lives

*Not built yet.* A background pass will place each top-level task by what it is
now. The first match wins:

1. `^prj`, recurring, `#agent`, or `#ref`: the main note.
2. Blocked with exactly one valid priority: the idea note, even when its date
   has passed.
3. Already in the idea note, Ready, scheduled for today, and not stamped fresh
   today: it stays there until it is answered or the day ends.
4. Anything else, closed tasks included: the main note.

A task stays where it is when Bob cannot be sure: two priorities, a pair with a
problem, or a block ID that both notes use.

## Conformance vectors

`tests/fixtures/idea_notes/vectors.json` is shared by the Rust lookup in
`src/native/idea_notes/` and its JavaScript twin in `bob-plugins`. Each case is
a small vault with three answers:

- `owners`: the owner of each idea note.
- `idea_notes`: the idea note each owner reaches.
- `pairs`: every pair with its problem, or `null` when it is sound. Rows sort by
  owner and then idea note, and a missing path sorts first.

A note that `owners` or `idea_notes` leaves out must have no answer.
