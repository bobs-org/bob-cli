# Turn a task back into a requirement or a note

Demoting undoes a promotion. A task that turned out to be one part of another task
goes back to the row it left, or under a task you choose, with its block ID and
everything it holds. A link such as `[[db#^empty-input]]` opens the same words before
and after.

It is the inverse of [splitting a bullet out](task-split.md). A
[merge](task-merge.md) is different: it retires the task as a cancelled record under
its old ID, so it also takes tasks that have a history of their own.

Preview the change before giving up the task's priority, schedule and type.

```sh
bob task demote --dry-run db:empty-input
bob task demote db:empty-input
```

If the preview finds no home, choose the task that should own the requirement.
For a plain note, name the line that holds the link.

```sh
bob task demote db:empty-input --into db:ship
bob task demote db:empty-input --row ideas:12
```

This file is the contract. The Rust side is the pure planner in
`src/native/task_demote/`, which plans one demote from a snapshot of the vault and
writes nothing. If an implementation disagrees with a vector, fix this page first in
the same change.

## Bring back in Obsidian {#bring-back}

On desktop, put the cursor on the link a split left under its task and press
[`Ctrl+Shift+T`](reference/plugins/bob-navigation-hotkeys.md#bring-back).
A `[>]` row brings back a requirement. A plain bullet containing only the
task link brings back a note. Use the shortcut without a count or selection.

The **Bring back** card shows the task and the row that will replace the
link. Check the counts, any renamed IDs and each field the row will lose.
`Enter` applies the change and leaves the cursor on the returned row.
`Esc` keeps the task. If Bob [refuses](#refusals), `Enter` does nothing.
When a merge would work, the card points to `Ctrl+Shift+M` on the linked task.

Bob saves open notes before running `bob task demote --dry-run --row`.
If a note in the preview changes, start again. **Undo** restores every
changed note, including repaired links, only while they all still match.
Without desktop Obsidian, Bob Ledger Tools or a new enough `bob`, the
shortcut keeps the usual link notice.

To choose the owner yourself, open [Send task to…](reference/plugins/send-task.md#tasks)
with `Ctrl+Shift+M` on a single task. Type `+` for this note or `db+` for the
`db` note. On a task row, check the preview and press `Alt+Enter` to make the
task a requirement with `--into`. Plain `Enter` still merges.

## 1. Where the task goes

| Case | Result |
| --- | --- |
| One open task holds a `[>]` row that links to it | The task takes that row's place |
| Several do | `demote_home_ambiguous`, which lists each; choose one with `--into`, or with `--row` when one task holds them all |
| None does | `demote_no_home`; choose a task with `--into` |
| `--into <task>` | The task becomes the last [requirement](task-requirements.md) of that one, which files its loose notes as any first requirement does. If that task holds the one `[>]` row for it, the row takes it back instead |
| `--row <note:line>` | The task takes that exact row's place |

A row takes a task back only if a link to the task is all it says, apart from its
checkbox and its birth minute. A row with other words, or with an `^id` of its own,
is never replaced, because those would be lost.

`--row` accepts:

- a `[>]` or `[ ]` requirement, which becomes the requirement again;
- a plain link bullet, which becomes a note again. It may be anywhere: under a task,
  in a drawer, or in a section that belongs to no task. This is the only way a plain
  bullet is replaced, because a link bullet is often just a link.

Rows of closed and recurring tasks, rows inside the task itself, and rows under a
dropped or carried requirement are not homes. When there is no other row, the refusal
says what is wrong with the one that exists.

Rows and links that are not chosen stay as they are, and still open the task's words.

## 2. What it writes

| Part of the task | Result |
| --- | --- |
| Its words | The row's words: `- [ ] <words> ^<id>`, or `- <words> ^<id>` for a note. Tags, links, spacing, and inline code are kept |
| Its ID, nested IDs, notes, nested requirements | Kept, one level deeper |
| `**Notes**` header | Removed; its notes move up to its level. Other drawers become ordinary notes |
| Schedule, Rotten, and other logs | Travel along as notes, and become logs again on the next promotion |
| Closed nested tasks and [Bob's warnings](task-anatomy.md#warnings) | Travel along |
| Priority, schedule, type, lane, freshness | Removed, and reported one by one |
| Any other inline field | Removed, and reported by its key |
| Creation date, creation minute, dependency `[id::]` | Removed without a report |
| Generated LINKED FROM line | Removed; Bob rebuilds these |

- **Birth minute.** The one on the replaced row stays, and a row without one stays
  plain. In a new home the [rule for a new requirement](task-requirements.md) applies:
  the requirement is born when the demote runs.
- **Fields.** A bracketed `[key:: value]` is a field whatever its key is. A
  parenthesized one is a field only if tasks use that key, because any other reads as
  prose: `Google Keep (ID:: gkeep)`.
- **The row's own children.** What someone wrote under the row while the task was away
  stays, below what comes back.
- **Indentation.** Within a note, lines keep their own tabs or spaces and only move to
  the row's depth. In another note, or under a chosen task, each level is spelled as it
  is there. Code blocks move with the note that holds them, and keep every byte inside.
- **Order.** Rows keep their order. Nothing is sorted.
- **Line endings.** A row keeps its note's line endings, and a note without a final
  newline keeps none.

### Mentions

When a note that comes along mentions another task, that task's generated
[mention](task-relations.md) now points back to the new owner. Bob removes the
old mention when the row has no owner or the mention would point to its own task.
Other sources keep their entries. This follows the same settings and precedence
rules as `bob task reconcile`.

### Block IDs {#block-ids}

An ID is in use as [split defines it](task-split.md#block-ids).

- Within a note, no ID changes and authored links stay as written.
- In another note, a row whose ID is already used there takes the next free number
  (`^border` becomes `^border-1`). Links to every row that moved follow, in every note.
  Links from the task's rows to rows that stay behind gain the name of the old note.
  As in a move, links in a frontmatter property follow only when it is an intention, a
  summary, or a reflection.
- When two rows of the task's note share an ID and one of them would move, the demote is
  refused (`demote_duplicate_id`), because a link to it could mean either row.

## 3. Refusals {#refusals}

A refusal writes nothing. Its message names the reason. When the task itself has to stay
a task but `bob task merge` would take it, the message ends with
`merging it still works`, and `merge_works` is true.

These depend on the task:

| Code | The task |
| --- | --- |
| `demote_closed` | is done or cancelled |
| `demote_project` | is a `^prj` |
| `demote_recurring` | is recurring |
| `demote_reading` | is a [reference task](highlights-ref-sync.md) |
| `demote_event` | is an event in a daily note |
| `demote_email` | is [wired to an email](gmail.md#watch), or carries a Gmail route warning |
| `demote_question` | is a [question](questions.md), or has an answer |
| `demote_gtd` | is a `#gtd` row |
| `demote_open_subtasks` | holds an open nested task |
| `demote_agent` | has an agent link, an `#agent` tag, or a SASE recipe |
| `demote_work_log` | has a Work Log |
| `demote_agent_log` | has an [Agent Log](task-anatomy.md#agent-log) |
| `demote_dependency` | has a [dependency](task-dependencies.md), or another task depends on it, open or closed |
| `demote_relation` | has a [relation](task-relations.md), in either direction. A text mention is none |
| `demote_pomodoro` | is linked under `## Pomodoros` in any daily note. Finished sessions and struck links count, because recorded time belongs to a task |
| `demote_duplicate_id` | shares an ID with another row of its note, or a row in it does |
| `demote_no_text` | has no words besides its fields |

These depend on where it would go, so another home may work:

| Code | The home |
| --- | --- |
| `demote_no_home` | does not exist |
| `demote_home_ambiguous` | could be one of several rows |
| `demote_owner_closed`, `demote_owner_recurring` | belongs to a closed or a recurring task |
| `demote_owner_inside` | is the task itself, or is inside it |
| `demote_row_missing` | names a note or a line that does not exist |
| `demote_row_not_link` | does not link to the task, says more than that, or is neither an open requirement nor a note |
| `demote_row_named` | has an ID of its own |
| `demote_row_excluded` | is under a dropped or carried requirement |
| `demote_note_requirements` | is a note, and the task has requirements |
| `demote_depth` | would nest a requirement more than 16 deep |

A locator that finds no task reports `task_not_found`, `not_a_task`, or
`ambiguous_note`, as it does for a merge.

Links are compared without regard to case. When a link's note name fits several notes
and the task's note is one of them, a refusal counts the link, and a home does not.

## 4. There and back {#there-and-back}

Promoting a row and then demoting its task gives back the same bytes in the same note.
That holds for:

- a requirement whose branch is already in [canonical order](task-anatomy.md): nested
  requirements first, then plain notes, then bold titles with notes under them. A
  promotion sorts any other order, and demoting does not unsort it;
- a note without a stamp or fields, through `--row`. A promotion drops those, so there
  is nothing left to give back.

A few things a promotion adds stay:

- a row or a task that had no ID keeps the one it got;
- a note that had no final newline keeps the one it got.

And some things are lost, because the promoted task no longer shows them:

- if the row itself held a bold `**Notes**` title, that title is taken for the header
  that promotions write;
- a promotion drops bracketed fields even from inline code, such as
  `` `[priority:: high]` ``, so those do not come back.

## 5. The plan {#plan}

The planner reports what a preview or an undo needs:

| Field | Meaning |
| --- | --- |
| `task` | Where the task stood: path, line, ID, and words |
| `home` | `kind` (`row`, `note`, or `task`), path, line, final ID, the row's text, its `depth`, and its `owner` |
| `rows` | The row and everything under it, as written |
| `requirements`, `notes` | How many nested requirements came along, and how many notes directly under the row |
| `dropped` | Each removed field, as `kind`, `name`, and `value`: `priority`, `schedule`, `type`, `lane`, `freshness`, then `field` |
| `links_kept` | Links to the row and to rows under it. Excludes the replaced link and any generated mentions that no longer lead to the row |
| `owner_notes_filed` | The chosen task's own notes that moved into its `**Notes**` drawer |
| `renamed_block_ids`, `repaired_files` | As in [split](task-split.md) |
| `postimages`, `write_order` | Each changed note, and the order to write them in: the row's note first and the task's old note last, so an interrupted write never loses the task |

### Command line {#command-line}

[`bob task demote`](reference/cli/task.md#bob-task-demote) takes one task as
`note:block-id` or `'[[note#^block-id]]'`. Choose at most one of `-i/--into TASK`
and `-R/--row NOTE:LINE`. Count lines from one, including frontmatter.

- `-d/--dry-run` shows the whole branch as it will read, counts the notes,
  requirements and links, and lists dropped fields and renamed IDs. It takes
  no lock and neither writes nor syncs.
- A live run takes the maintenance lock, syncs, plans from a fresh scan and
  checks the inputs again before writing. It refreshes the task groups and
  counts in the same batch. The destination goes first, then any other notes
  with repaired links, then the source. When source and destination share a note, Bob writes it once, first. Bob commits just the files it wrote
  and syncs again. Use `-o/--offline` to skip both syncs and commit locally.
- `-r/--retry-timeout SECONDS` sets the lock wait and the time to retry a
  concurrent edit before any file is written. The default is 60. Use 0 to
  fail immediately. A partial write is never retried.

### JSON report {#json}

`-f/--format json` returns one object with `schema_version: 1`, `ok` and
`dry_run`. A successful plan includes the fields above from `task` through
`repaired_files`. The source line is the old one. The home and owner lines
are the final ones after regrouping. All line numbers start at one.

The command reports files in the same form as [merge](task-merge.md#9-command-line).

| Field | Meaning |
| --- | --- |
| `planned_paths` | Vault-relative paths in write order, including on a dry run |
| `write_images` | One `path`, `before_sha256` and `after_sha256` per planned file. A client can save the originals before writing and verify the hashes before Undo |
| `applied_paths`, `deferred_paths`, `recovery_directory` | Files already written, files still pending and the location of recovery copies, if any |
| `git` | `mode` (`dry_run`, `offline`, `sync` or `not_a_worktree`), `pre_sync`, `commit` and `post_sync` |
| `error` | `null` on success. On failure, `stage`, `code`, `message`, `hint` and `merge_works`. A commit or sync failure can follow a successful write |

## 6. Messages {#messages}

Clients show `message` as it is. `{T}` is the task's `^id`, and `{at}` is
`note.md:line`.

| Code | Message |
| --- | --- |
| `demote_no_home` | `No open task holds a [>] row for {T} — choose its task with --into` |
| `demote_home_ambiguous` | `{n} rows link to {T}: “{task}” ({at}), … — choose one with --into` (or `--row`) |
| `demote_pomodoro` | `A Pomodoro links to {T} ({at}, and {n} more) — merging it still works` |
| `demote_dependency` | `{T} has a dependency — …` or `“{task}” ({at}) depends on {T} — …` |
| `demote_relation` | `{T} is related to another task — …` or `“{task}” ({at}) is related to {T} — …` |
| `demote_agent` | `{T} has an agent link — …`, `{T} asks for an agent with #agent — …`, or `{T} has a SASE recipe — …` |
| `demote_note_requirements` | `{T} has requirements, and a note cannot hold them — choose a task with --into` |
| `demote_duplicate_id` | As [split words it](task-split.md#5-canonical-copy) |

## 7. DM vector index {#vectors}

`tests/fixtures/task_demote/vectors.json` pins the planner byte for byte; its README
describes the fields. bob-cli owns the file.

| ID | Covers |
| --- | --- |
| DM01 | A task goes back to the [>] row it left, with everything it holds |
| DM02 | Two open tasks hold a row for it |
| DM03 | No task holds a row for it |
| DM04 | --into makes it the last requirement of a task that had none, which files its own notes |
| DM05 | --into chooses between the tasks that hold a row for it |
| DM06 | --into another task leaves the old row and its link alone |
| DM07 | --row chooses between two rows of one task |
| DM08 | --row turns a plain link bullet back into a note |
| DM09 | --row takes a link bullet outside every task |
| DM10 | --row takes an open requirement that only links to it |
| DM11 | A row of a closed task is no home while an open task has one |
| DM12 | Two rows of one task need --row |
| DM13 | A row with words of its own is not replaced |
| DM14 | --row refuses a bullet with words of its own |
| DM15 | --row refuses a line that links elsewhere |
| DM16 | --row refuses a line the note does not have |
| DM17 | --row refuses a dropped requirement |
| DM18 | --row refuses an entry of a log |
| DM19 | A row under a dropped requirement is out of scope |
| DM20 | A row with an ID of its own is not replaced |
| DM21 | The Notes header goes and its notes stay; other drawers become notes; logs travel |
| DM22 | Priority, schedule, type, lane, freshness, and other fields go and are reported |
| DM23 | A row without a birth minute stays plain |
| DM24 | In a new home the requirement is born now |
| DM25 | A requirement born with its new task stays plain |
| DM26 | A closed nested task and a warning row travel |
| DM27 | Code keeps its bytes, and so do words that look like fields |
| DM28 | What the row already holds stays, below what comes back |
| DM29 | CRLF line endings stay |
| DM30 | A note without a final newline keeps none |
| DM31 | A task that stands above its row, with a blank line on each side |
| DM32 | Back to a row in another note, links follow and tabs become spaces |
| DM33 | An ID the other note uses gets a number, and every link follows |
| DM34 | --into a task in another note |
| DM35 | A plain link bullet in another note |
| DM36 | A planned Pomodoro links to it |
| DM37 | A finished Pomodoro on any day links to it, struck or not |
| DM38 | A daily note may link to it outside the Pomodoros |
| DM39 | It depends on another task |
| DM40 | Another task depends on it |
| DM41 | It is related to another task |
| DM42 | Another task is related to it |
| DM43 | It has an agent link |
| DM44 | It asks for an agent |
| DM45 | It has a SASE recipe |
| DM46 | It has a Work Log |
| DM47 | It is recurring |
| DM48 | It is a project |
| DM49 | A project with open work cannot be merged either |
| DM50 | It is a reading |
| DM51 | It is an event |
| DM52 | It is wired to an email |
| DM53 | It is a question by its type |
| DM54 | It has an answer |
| DM55 | It is a #gtd row |
| DM56 | It is closed |
| DM57 | It holds an open task |
| DM58 | The task that holds its row is closed |
| DM59 | The chosen task is recurring |
| DM60 | It cannot go under itself |
| DM61 | It cannot go under a task it holds |
| DM62 | The branch would nest 17 deep |
| DM63 | A note cannot hold its requirements |
| DM64 | A row under it shares its ID with another row |
| DM65 | It has no words |
| DM66 | No task has that ID |
| DM67 | A mention follows the new owner and leaves other sources alone |
| DM68 | It has an Agent Log |
