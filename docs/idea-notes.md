# Idea notes

An idea note is the second note of a large area or project. It holds the
owner's **parked** tasks: open tasks that are Blocked and have a priority, P1
to P4. The main note then shows only live work.

An idea note is storage, not a home. A task in `sase_ideas.md` is still a
`sase` task.

**What works today.** Bob recognizes idea notes, knows whose tasks they hold,
finds a task by its owner's name wherever it sits, lists those tasks under the
owner in every picker, blocks, cancels, and counts them with their project, keeps
block IDs unique across the pair, and shows the open tasks' counts on the cards of
both notes in Obsidian. [`bob ideas enable`](#bob-ideas-enable) sets up a pair, and
[`bob ideas disable`](#bob-ideas-disable) takes it apart. In between,
[`bob tick`](tick.md) runs [`bob ideas sync`](#bob-ideas-sync) every 15 minutes.
The guide [Keep parked tasks in an idea note](guides/keep-parked-tasks-in-an-idea-note.md)
has the steps.

## The two links

[`bob ideas enable`](#bob-ideas-enable) writes both. The owner names its
idea note, and the idea note names its owner:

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

`bob props update` refuses to change the key on an area or project, because
linking or unlinking alone would leave the tasks behind.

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

## When the project is blocked

Parked tasks wait with their project exactly as the tasks in the main note do.
[Task dependencies §13](task-dependencies.md#13-project-dependencies) has the
full rules. For an idea note they mean:

- When the project's `^prj` is blocked, or a parent project is, each open
  parked task becomes Blocked and gets `#prj_is_blocked`.
- When the last project reason clears, parked tasks lose the tag. One without a
  reason of its own recovers, and the close that freed it offers it under the
  project's name.
- After a close in either note, Bob can offer what is left in both. Planned
  work in either note means there is nothing to offer.
- A `^prj` that depends on one of its own parked tasks never waits on it.
  Capture refuses to add that link, and reconcile keeps an existing one but
  warns `project_internal_dependency`.

Reconcile, closes, and links follow the idea note's `parent:`. Adding a
prerequisite to `^prj` from capture follows the owner's key. If the key is
missing, the next reconcile blocks the parked tasks.

An area has no `^prj`, so it never blocks its idea note.

## When the project ends

- **Canceling** a project cancels its parked tasks too, each with the same
  Cancel Log entry as a task in the main note. The entry links the project's
  `^prj`. See [Cancelling a project](projects.md#cancelling-a-project).
- **Reopening** it restores them wherever they are by then, in the idea note or
  back in the main note.
- **Finishing** it (`[x]`) leaves them open, like any other open task.
- **A project with parked tasks is not finished.** Bob offers `^prj` only after
  the last task in either note closes, and until then `bob projects sync` keeps
  `#hide` on it. A parked task with its own `#hide` does not count here, as in
  the main note.
- **Counts:** `open`, `shown`, and `today` in `bob projects list` cover both
  notes. So do the words that say how many tasks a cancel takes or a close
  leaves open.
- `bob task merge` refuses an open `^prj` while either note has open tasks.

Like reconcile, these rules follow the idea note's `parent:`. The preview words
in capture follow the owner's key.

A project's date is still copied only onto tasks in the main note. A
[kept version](snapshots.md) covers one note, so its open-task count leaves out
parked tasks.

## Block IDs

The two notes of a pair share one set of block IDs, because a task keeps its ID
when it moves between them. Case does not matter, as everywhere else.

- **New IDs:** an ID that Bob makes or suggests is free in both notes. That
  covers capture, agents, splits, dependency and relation links, reading tasks,
  Google Keep, and the next turn of a recurring task.
- **Typed IDs:** capture and `bob capture-task-id` refuse an ID that the other
  note uses, and name that note.
- **Arriving tasks:** a task that moves, splits, or is sent back into one note
  of a pair takes a free name when either note has its ID. A task that only
  crosses the pair keeps its ID.
- **Archive:** closed tasks go home before they are archived, so an idea note
  reserves the IDs in its owner's archive.

Going from the owner follows its key. Without the key, new IDs in the owner
avoid only its own. IDs in the idea note still avoid the owner's.

## What works on an idea note

| Action | In an idea note |
| --- | --- |
| [Merge](task-merge.md) a task into one there, or from there | Works as in an area or project |
| [Put back](conflicts.md) a task that a sync set aside | Works. It goes under `## Tasks` when its old place is gone |
| Status lanes and counts | None. The groups are by priority |
| [Archive](task-archive.md) closed tasks | Skipped. They go home first |
| [`bob task move`](task-move.md) into it | Refused. The message names the owner |
| [`bob ref reparent`](ref.md) to it, or any other parent choice | Refused. The message names the owner |

An [agent note](agents.md)'s `parent:` is always the owner. Only its `task:`
link names the idea note.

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

## Finding a task

Name the task by its owner, and Bob looks in both notes. With `^wash-car`
parked in `sase_ideas.md`, `@sase+wash-car`, `sase:wash-car`, and
`[[sase#^wash-car]]` all reach it:

| `^id` is in | Bob uses |
| --- | --- |
| The owner only | The owner |
| The idea note only | The idea note |
| Both | Neither. The command refuses with `task_in_both_notes` |
| Neither | The owner, so its usual "no task" error does not change |

- **Any line counts.** An ID on a requirement or a plain bullet is taken too.
- **Results name the real note.** Links that Bob writes, and paths in its
  reports, say `sase_ideas`. This includes `route` in capture's JSON.
- **The idea note's own name works.** `sase_ideas:wash-car` looks there only,
  so it also settles an ID that both notes use.
- **`^prj` is always the owner's.** So is a key without an ID, such as
  `sase@1a2b3c4d`, which stands for a line of the note it names.
- **The archive comes last.** Bob looks in both live notes before `done/`.
- **An owner without the key** is read alone, as before.

This covers every capture form that names an existing task, and the commands
that take a task's address: `bob task merge`, `move`, `split`, `demote`,
`relate`, and `close-after`; `bob snooze`; `bob questions`; `bob agents`;
`bob bank flag -a`; `bob types suggest`; and `bob ref create -R`.
`bob templates` also counts a parked task as one that exists.

`bob task move SOURCE DEST -b ID` moves from one note at a time. When its IDs
are in different notes, it refuses with `move_two_sources` and points to
`bob task move --to`.

## In the pickers

Capture's pickers and completion list a parked task as its owner's. Its section
starts with `ideas`:

| Typed | Row | Inserted |
| --- | --- | --- |
| `:wash` | `sase › ideas › P1` · Wash the car | `@sase:wash-car` |
| `@sase+wash` | The same | `wash-car`, for `@sase+wash-car` |
| `+wash` | The same | `@sase+wash-car` |
| `&wash` | The same | `&sase:wash-car` |
| `((wash` | The same | `[[sase_ideas#^wash-car]]` |

- **Where:** the `:`, `+`, `&`, `*`, `^`, `!`, `~`, and `((` pickers,
  `@sase+`, `@sase:`, `>` merge targets and `<` sources, Go To, drawers, related
  tasks, block ID prompts, and `bob capture-tasks`.
- **Order:** where a list goes note by note, parked tasks come right after the
  owner's own. Otherwise they rank like any other task.
- **Links and paths name the real note.** Go To opens `sase_ideas.md`. In JSON,
  `note_path` and `target` name it, while `route`, `locator`, and `section` are
  for display.
- **No destination:** `@sa` offers `sase` and never `sase_ideas`.
- **Moves under a project note:** the `- ^` list leaves parked tasks out,
  because capture cannot move one from there.

Some rows need the idea note's own name, or cannot be picked:

| Case | Row |
| --- | --- |
| The owner has no `idea_note:` key | Vault-wide pickers still list the task under its owner, and insert `sase_ideas:wash-car`. Pickers for one note, such as `@sase+`, leave it out |
| Both notes use the ID | The owner's row is disabled and says to rename one. The parked row inserts `sase_ideas:wash-car`. In `@sase+` both are disabled |
| `parent:` reaches no owner | Vault-wide `&`, `*`, `!`, and `~` list the task under `sase_ideas`. Lists by area and project leave it out |

## Capture routes

An idea note takes no new content. A capture that would add a task, a section
bullet, a project note, or a reading-queue link there is refused, and so is a
`>` line that would move or merge a task into the note:

```bash
bob capture 'Buy milk @sase_ideas'
```

```text { .no-copy title="Output" }
bob capture: capture item 1 starting on line 1: sase_ideas holds parked tasks; use @sase
```

The code is `idea_note_holds_no_captures`. `@@sase_ideas` and
`--route sase_ideas` are refused too. `bob capture-parse` reports the same
message with a rewrite to `@sase`. When `parent:` reaches no owner, the message
ends with `fix its parent: link`, and there is no rewrite.

The address of a task that is already there, such as `@sase_ideas+wash-car`,
works: it adds to that task and not to the note.

## Where a task lives

[`bob ideas sync`](#bob-ideas-sync) places each top-level task by what it is
now. The first match wins:

1. `^prj`, recurring, `#agent`, or `#ref`: the main note.
2. Blocked with exactly one valid priority: the idea note, even when its date
   has passed.
3. Already in the idea note, Ready, scheduled for today, and not stamped fresh
   today: it stays there until it is answered or the day ends.
4. Anything else, closed tasks included: the main note.

A task moves with everything under it: subtasks, notes, drawers, and blocks. A
subtask never moves alone. Links and dependencies in every note, `done/`
included, follow it. Anything in inline code says nothing about a task.

A task stays where it is when Bob cannot be sure. These are the codes:

| Code | Why the task stays |
| --- | --- |
| `two_priorities` | It has more than one priority |
| `in_both_notes` | Both notes use its block ID, or the ID of a line under it, and the two differ. Keep one |
| `unclear_block` | It ends inside a code block or comment |
| `move_…` | The [move](task-move.md) would be unsafe. The message says why |

When both notes have exact copies of a task, an earlier move was cut short. Bob
finishes it by removing the old copy.

A task that comes home lands under `## Tasks`. Bob does not remember the heading
it once had.

## Groups

Bob groups the tasks of an idea note under `## Tasks`:

```markdown
## Tasks

### Due today

### P1

### P2
```

- There is one group per configured priority level, and empty groups are left
  out. A missing `## Tasks` is added at the end.
- Each group is sorted by scheduled date, soonest first. Tasks without a date
  come last, and ties keep their order.
- A task that Bob cannot place stays above the first group.
- Your text under a group stays there and keeps the group. Your own headings
  stay too.

Only `bob ideas sync` regroups, so rows do not jump while you read. If
regrouping would change any other line, Bob leaves the note alone and warns.

## Commands

### `bob ideas list`

```bash
bob ideas [list] [-b DIR] [-f human|json]
```

Lists each pair with its open tasks per priority, subtasks included, how many
are due today, and how many wait to move. Below them are the areas and projects
without an idea note that hold 20 or more parked tasks. It only reads, and runs
on any machine.

### `bob ideas check`

```bash
bob ideas check [-b DIR] [-f human|json]
```

| Severity | Codes |
| --- | --- |
| Error | Every [pair problem](#pair-problems), and `in_both_notes` |
| Warning | `two_priorities`, `unclear_block`, `move_…`, and `wrong_note` |

`wrong_note` is a task that the next sync will move, so it is normal for a
while. The command exits 1 only on errors. It only reads, and runs on any
machine.

### `bob ideas enable`

```bash
bob ideas enable NOTE [-b DIR] [-n] [-f human|json] [-N NAME]
```

Gives an area or project an idea note. It creates `<NOTE>_ideas.md` beside the
owner, adds the `idea_note` key, and moves every parked task in one commit, such
as `bob ideas enable sase (78 tasks)`. There is no limit on the number of tasks.
`NOTE` is a name such as `sase` or `@sase`, or a path.

| Option | Meaning |
| --- | --- |
| `-n`, `--dry-run` | Show the steps and the moves. Takes no lock and writes nothing |
| `-N`, `--name NAME` | Use another file name, with lowercase letters, digits, `_`, and `-` |

Running it again is safe. It finishes a start that is only half there, and
otherwise moves the tasks that wait:

| What is there | What it does |
| --- | --- |
| Both links | Moves the tasks that wait |
| An idea note whose `parent:` is this owner, but no key | Adds the key |
| A key that names no note | Creates that note |
| A key that names another kind of note | Refuses. `-N` replaces the key |

### `bob ideas disable`

```bash
bob ideas disable NOTE [-b DIR] [-n] [-f human|json]
```

Brings every task home, whatever its state, and removes the key in the same
commit. It works for closed projects, and without the key too.

- **The idea note is deleted** when it has nothing but the two links, `## Tasks`,
  and the group headings. Bob warns about notes that still link to it.
- **With other text it stays.** Move the text and delete the note yourself. Until
  then `bob ideas check` reports it as `one_way`, and `enable` takes it up again.
- **All or nothing.** When one task cannot go home, nothing is written, and the
  task is listed with the reason.
- **A key that names another kind of note** is removed. That note is not touched.

`enable` and `disable` follow the same rules as [`sync`](#bob-ideas-sync) for the
machine, the lock, the Git sync, and crashes. They add these codes:

| Code | Meaning |
| --- | --- |
| `note_missing`, `note_ambiguous` | `NOTE` names no note, or more than one |
| `not_an_owner` | `NOTE` is not an area or a project. The message says what it is |
| `project_closed` | `enable` only: the project is done or canceled |
| `name_taken` | The file name is in use. The message says what that note is |
| `name_invalid` | The file name has other characters |
| `already_on` | The owner has an idea note with another name than `-N` |
| `two_idea_notes` | More than one idea note says it belongs to the owner |
| `pair_unsound` | The pair would still have a [problem](#pair-problems) |
| `tasks_left` | `disable` only: a task cannot go home |
| `frontmatter_unclear` | The owner's properties cannot be edited safely |

### `bob ideas sync`

```bash
bob ideas sync [-b DIR] [-n] [-f human|json] [-m N] [-s DURATION]
```

| Option | Meaning |
| --- | --- |
| `-n`, `--dry-run` | Show what would move. Takes no lock and writes nothing |
| `-m`, `--max N` | Stop before writing when more than N tasks would move. The default is 25 |
| `-s`, `--settle DURATION` | Leave a pair alone when either note changed within this time, such as `10m` or `1h` |

A run with nothing to do takes no lock, uses no Git, and writes nothing.
Otherwise it takes the maintenance lock, syncs, plans again, and writes both
directions and every link in one commit, such as
`bob ideas sync (3 tasks in 2 pairs)`. Then it syncs again.

[`bob tick`](tick.md) runs it with `-s 10m` as its `ideas` step.

- **One machine moves tasks:** the one
  [enrolled for the note queue](vault-git-sync.md#note-queue). Without one, any
  machine that is not in `notes.servers`. The others refuse with
  `not_the_moving_machine`, and can still preview.
- **You win.** A note that changed less than 2 seconds ago is given that long to
  settle. If a note changes after planning, Bob plans once more and then leaves
  it to the next run.
- **A crash loses nothing.** Parked tasks are written before they are removed,
  and the next run or sync undoes a half-done write.
- **An edit on another machine is kept.** A change that is synced before the
  move goes along. If it arrives later, the changed copy stays in the old note
  next to the moved one. `check` reports `in_both_notes`, and
  [`bob conflicts`](conflicts.md) has an open conflict for it.
- **A failed sync stops the run** before it writes. If only the sync at the end
  fails, the change stays committed and Bob warns.

The command exits 0 when the run worked, even if it left tasks where they are.
It exits 1 with one of these codes, or a code of the guarded write:

| Code | Meaning |
| --- | --- |
| `not_the_moving_machine` | Another machine moves tasks, or Bob cannot tell which one does |
| `too_many_moves` | More tasks than `--max` would move. Nothing was written |
| `stale_note` | A note changed twice while Bob was planning |
| `lock_busy` | Another maintenance run holds the lock |
| `sync_failed` | The sync before the move failed or found a conflict |
| `not_a_worktree` | The vault is not in Git |
| `config` | The priority levels cannot be read |

### JSON

Each command takes `-f json` and prints one object with `schema_version`, `ok`,
and `command`. Paths are relative to the vault, and lines start at 1. A failed
run adds `error` with `code`, `message`, and `hint`.

- **`list`:** `pairs[]` has `owner`, `idea_note`, `problem`, `levels[]` (`label`,
  `count`), `due_today`, and `waiting`. `candidates[]` has `note` and `parked`.
- **`check`:** `counts` and `findings[]`, each with `path`, `line`, `code`,
  `severity`, and `message`.
- **`sync`:** `pairs[]` has `owner`, `idea_note`, `state`, `problem`, `moves[]`,
  `left[]`, and `regrouped`. Next to it are `counts`, `repaired_files[]`,
  `commit`, `sync`, and `warnings`.
    - `state` is `current`, `changed`, `too_fresh`, or `unsound`.
    - A move has `level`, which is null for a task that goes home, and `finished`
      when only an old copy was removed.
    - `left[]` has the `code` and `message` that say why a task stays.
    - `sync` is null when the run had nothing to do.
- **`enable` and `disable`:** as `sync`, with `switch` and `cannot_apply` in place
  of `max` and `settle`. `counts.files` is how many notes change.
    - `switch` has `owner`, `idea_note`, `on`, `key` (`added`, `replaced`,
      `removed`, `unchanged`), and `note` (`created`, `existing`, `deleted`,
      `kept`, or null). It is null when the run was refused earlier.
    - `cannot_apply` is for previews. It has the error a real run would stop with
      on a machine that does not move tasks, else null.

## In Obsidian

The plugins show a parked task as its owner's:

- Lane and Today walk toasts, the `((` picker, and the Depends on, Blocks, and
  link pickers name its note `sase › ideas`. Links they write name the real
  note.
- Tasks of the other note come right after this note's own in those pickers,
  from either side of the pair. An empty filter lists them too.
- The review interval is the owner's `task_refresh`.
- The *Idea note* row of the `=` settings editor turns the idea note on or off. It
  shows the name or `Off`. Choosing it says how many tasks would move and how many
  notes would change, and Enter then runs `bob ideas enable` or `disable`. On a
  machine that may not move tasks the row is locked and says why.

The owner's card has a row for its parked tasks, such as
`💡 sase ideas   P1 11   P2 14   P3 55   ·  5 due`:

- Each count is every open task of that priority in the idea note, due ones
  included. A priority with no tasks is left out. `due` counts the tasks that
  belong in `Due today`.
- A count opens the idea note at that heading. The name opens the note.
- The idea note has a small card with a link to its owner, the number of open
  tasks, the same counts, and the next date after today.
- The counts come from the Tasks plugin. Until it has loaded, the row is only the
  link, never zeros.

They also treat a project and its idea note as one project:

- A change to what `^prj` waits for, or to its date, blocks or frees the parked
  tasks in the same gesture. The notice counts them as parked tasks.
- A parked task gets `#prj_is_blocked`, not a copy of the project's date. If it
  brought a copy from the main note, that copy follows the project's date.
- The Depends on and Blocks pickers do not let `^prj` wait on a task in its own
  idea note.
- After a close in either note, the offers cover both, under the project's name.
  Planned work in either note means there is nothing to offer. Parked tasks also
  keep a project from looking finished.
- A new block ID must be free in both notes, and so must the ID of a task that
  moves in from elsewhere. The refusal names the note that has it. A task that
  only crosses between the two notes keeps its ID.

## Conformance vectors

`tests/fixtures/idea_notes/vectors.json` is shared by the Rust lookup in
`src/native/idea_notes/` and its JavaScript twin in `bob-plugins`. Each case is
a small vault with three answers:

- `owners`: the owner of each idea note.
- `idea_notes`: the idea note each owner reaches.
- `pairs`: every pair with its problem, or `null` when it is sound. Rows sort by
  owner and then idea note, and a missing path sorts first.

A note that `owners` or `idea_notes` leaves out must have no answer. The
JavaScript twin checks those two. Only Rust lists pairs, so only Rust checks
`pairs`.
