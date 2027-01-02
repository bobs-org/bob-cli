# Conflicts: what sync set aside

A **conflict** is one change that is not in your vault although somebody made it, and that
nobody has decided about. `bob conflicts` lists them, `bob conflicts resolve` puts a change
back or leaves the note as it is, and `bob conflicts undo` takes the last answer back.

In Obsidian, [Bob Conflicts](reference/plugins/bob-conflicts.md) shows the same list as a
card that opens with `]c`. Bob Mac Capture shows a red badge and the way to the card. For the
steps, see [Resolve a sync conflict](guides/resolve-vault-conflict-copy.md).

This page is the contract for the commands, their JSON, and what opens and closes a conflict.
How sync decides what to keep is in [Conflict policy](vault-git-sync.md#conflict-policy).
The code is `src/native/conflicts/`.

## What counts

A saved copy under `_conflicts/` is a record; its tasks never appear as links, chips, or counts.

| Source | `cause` | What is listed |
| --- | --- | --- |
| Two machines changed the same thing | `merge` | The change that is not in the note, one row per task, line, or file |
| A note was overwritten with another note's text | `clobber` | The text that was replaced. Your committed version is back in the note |
| Somebody typed into a note while a merge was unfinished | `interrupted` | The whole text, conflict markers included. The note has the finished merge |
| A linked task vanished | `task_loss` | The whole task as it was last published |
| A change a server [queued](vault-git-sync.md#note-queue) could not be made safely | `queue` | The task as the change would leave it |

A task that you took out yourself and that nothing links to is not a conflict. It is listed
under **Recently removed** for 14 days, in case it was a mistake. That needs `--removed`.

A task a merge already set aside is not reported as lost too. Conflicts from before Bob
kept a [journal](vault-git-sync.md#conflict-journal) are not listed.

## When one closes

[An answer](#bob-conflicts-resolve) closes a conflict. It also closes by itself when its
change is in the vault again, by any route: retyped, pasted, undone in the editor, or
synced from another machine. It leaves the list at once.
The next `bob vault-sync` saves that as an answer, so a later edit of the same line does
not bring it back.

Bob looks for the change itself, not for something that resembles it:

| Conflict | Closes when |
| --- | --- |
| A lost task | A task with its title has everything the lost one had, in any note. Later edits are fine |
| An edit | Applying the set-aside edit to the block would change nothing. After a [demotion](task-demote.md), Bob also checks the same ID in the form the other host saved, whether task or row |
| A move | The block is where the move wanted it |
| A deletion | The block is gone |
| A file | The file has the other version's content |
| Text saved during a merge | The note has the same content, or everything the text had changed. Text with conflict markers in it waits for `keep` |
| A held change | The task has what the change wanted |

A block ID alone proves nothing. A task that came back without its notes stays open as an
**incomplete task**. When the note, the block, or the saved version is gone, the conflict
stays open and `reason` says what is missing.

If two machines answered one conflict differently before they synced, it opens again and
`reason` names both answers.

## `bob conflicts`

`bob conflicts` is short for `bob conflicts list`. It is read-only: it never changes a note,
a journal, or the Git index.

| Option | Meaning |
| --- | --- |
| `-b`, `--bob-dir DIR` | The vault. Defaults to `BOB_DIR` or `~/bob` |
| `-f`, `--format FORMAT` | `human` (default) or `json` |
| `-r`, `--removed` | Also list tasks removed in the last 14 days |

Exit code 0 means that the list was printed, also when something is open or sync has
stopped. 1 means that the vault or a journal cannot be read, and 2 is a usage error.

A stopped sync comes first, even when nothing is open. With nothing open the command reads
the journals and the sync status, and no notes.

## `bob conflicts resolve`

```bash
bob conflicts resolve -i c-4f1a90b2c7d3            # the default choice
bob conflicts resolve -i c-4f1a90b2c7d3 -c keep    # leave the note as it is
bob conflicts resolve -A -d                        # preview every safe restore
bob conflicts resolve -A -R 5b0e7d2c9a1f4e63       # make them
```

| Option | Meaning |
| --- | --- |
| `-A`, `--all` | Restore every lost task marked `bulk_safe`. The rest stays open, and the output says how many are left |
| `-b`, `--bob-dir DIR` | The vault |
| `-c`, `--choice CHOICE` | `restore`, `keep`, or `delete`; for a held change `retry` or `dismiss`. Without it each conflict gets its `default` |
| `-d`, `--dry-run` | Show what would change, and the revision to send with the answer. Writes nothing |
| `-f`, `--format FORMAT` | `human` (default) or `json` |
| `-i`, `--id ID` | The conflict. Repeat it to answer several with one choice |
| `-R`, `--revision REVISION` | The list you saw. Needed for several conflicts, for a choice that replaces or deletes something, and with `-f json` |

### What an answer does

Only the `choices` a conflict lists can be made. Bob plans each one while it makes the list,
so what is offered works. Where it would have to guess, only `keep` (or `dismiss`) is offered
and `reason` says why. Compare the two versions and edit the note by hand then, and the conflict closes
by itself.

| Conflict | `restore` | Not offered when |
| --- | --- | --- |
| A lost task | Puts the whole task [where it was](#where-a-task-goes) | Its ID is taken, or its place is gone. A lost Google event is [the calendar's](gcal.md#reset-a-day-f) |
| An incomplete task | Adds what the lost version had and the task does not | What is there was changed in another way |
| An edit | Makes the same edit to the block as it is now, so later edits stay | The same words were edited since, or more than one block could be meant |
| A move | Moves the block as it is now | The place it moved to is gone |
| A file, or a note replaced as a whole | Writes the other version, byte for byte | The file has changed since sync kept it |

Text saved during a merge only offers `keep`. Bob cannot tell which of its lines were typed,
and putting it back whole would undo what the finished merge has from the other machine.
Compare the note with the `copy` and take over what you want.

`delete` takes out the block or the file that the other side had deleted. A file must not
have changed since, and a heading must have nothing under it. `keep` changes no note and
only records the answer. Links are never redirected.

A [held change](vault-git-sync.md#held-changes) has choices of its own. `retry` lets the enrolled machine make the change in its next sync. It is offered only
when that would work, so repair what `reason` names first. `dismiss` drops the change and
those that wait for it. Neither changes a note, but for one case: without its reading task a
reference gets the status `abandoned`, or `read` if it was read before. The choice's
`warning` says which.

### Where a task goes

A task goes back under its old heading and its old parent task: below the nearest task that
was above it and is still there, else above the nearest one that was below it, else to the
top. When an area, project, or [idea note](idea-notes.md) no longer has that
heading, a top-level task goes in with
the other tasks, as a new one would. `reason` says so, and `-A` leaves it alone. Counts and
status lanes are brought up to date in the same write.

`-A` also leaves alone what needs a look first: edits and deletions, a task tagged for an
agent, a task whose title is still in the note, and everything under Recently removed.

### When nothing is written

An answer holds the vault lock and checks everything again. It lands completely or not at
all: the notes, the answers, and what undo needs are one local commit, and the next
`bob vault-sync` publishes it. Other edited or staged files stay as they are.

| Exit code | `error.code` | Meaning |
| --- | --- | --- |
| 1 | `sync_halted`, `lock_busy` | A merge is unfinished, or a sync is running |
| 1 | `clobbered_note` | The note has just been overwritten with another note's text. Run `bob vault-sync` first |
| 1 | `git_busy`, `recovery_pending`, `not_a_worktree`, `unsafe_path`, `verify_failed`, `io`, `io_error` | The commit could not be made. Nothing changed |
| 1 | `vault_unusable`, `journal_unreadable`, `internal` | As for [the list](#json) |
| 2 | `agent_refused` | [An agent](#agents) asked |
| 2 | `revision_required`, `receipt_required` | Say which list or answer this is about |
| 2 | `choice_unavailable` | The conflict does not offer that choice |
| 2 | `nothing_safe` | `-A` found nothing that can go back unseen |
| 2 | `nothing_to_undo`, `unknown_receipt` | No answer was given here, or not that one |
| 3 | `stale_note` | The list or a note is not what `-R` names. Look again |
| 3 | `not_open` | The conflict was answered, or closed by itself |
| 3 | `superseded_receipt` | Another answer came after this one, or sync has made the change it allowed |
| 3 | `overlapping_edit` | The lines the answer wrote were edited since |

One stale conflict refuses the whole selection.

## `bob conflicts undo`

`bob conflicts undo` takes back the last answer given on this machine, with every conflict it
was about, and opens them again. `-r`, `--receipt` refuses unless that is the last answer.
Run it again to take back the one before.

An untouched note reads as it did before, byte for byte, also after a sync or a restart.
Later edits elsewhere in the note stay. If one is in the same place, or another machine has
answered since, nothing is written and the message says why. Undoing `keep` changes no note.
A `retry` can be taken back until sync has made the change.

## Agents

An agent can run `bob conflicts`, but `resolve` and `undo` refuse it, also with `-d`. What
sync set aside is the user's work, so the user decides.

## Notifications

Vault-sync names a new conflict once, with the note and the key that opens the list in
Obsidian:

```text
Sync set aside "Order seed trays" in garden. Press ]c in Obsidian.
```

While anything stays open it repeats every two hours, starting with `Still open:`. A conflict
that another machine recorded is named here too, when it arrives. A cycle sends one
notification at most, whatever it found. Each machine keeps its own clock, as
`conflict_reminder` in the [status record](vault-git-sync.md#status-checks).
The machine that makes [queued changes](vault-git-sync.md#note-queue) uses the same clock to
say that it cannot.
`BOB_VAULT_SYNC_NOTIFY=0` and dry runs send nothing and leave the clock alone.

## JSON

`bob conflicts -f json` prints one object with `schema_version: 1`. Clients draw what it says.
They never read a note, a journal, or a diff to find out more. Shared examples are in
`tests/fixtures/conflicts/`, and a test compares them with the real output.

Every field below is always there. "Or null" says which ones can be empty.

| Field | Meaning |
| --- | --- |
| `ok` | `true` |
| `counts` | `open`, which is the sum of `tasks`, `edits`, and `files`; and `removed`, counted also without `-r`. `edits` includes deletions and held changes. Without `-r`, `removed` can still count a task that is back but not synced yet |
| `sync` | Whether [sync is running](#sync-state) |
| `revision` | A name for exactly this list: its rows, their choices, and the version of each note. Send it back with an answer, so an answer to an older list is noticed |
| `undo` | The last [answer](#bob-conflicts-undo) given on this machine, or null: `receipt`, `label`, `at`, and `ids`. It is null once another machine has answered one of them, or sync has made the change it allowed |
| `items` | The open [conflicts](#items): lost tasks first, then edits, then files, each newest first |
| `removed` | Recently removed tasks in the same shape. Empty without `-r` |
| `warnings` | Journal lines that cannot be read, and other gaps in the evidence |

A failure prints `ok: false`, `schema_version`, and `error` with a `code` and a `message`:

| `error.code` | Meaning |
| --- | --- |
| `vault_unusable` | The vault is not a directory |
| `journal_unreadable` | A journal cannot be read at all, so nothing is known |
| `internal` | The report could not be printed |

### Sync state

| `sync.state` | Meaning |
| --- | --- |
| `ok` | The last cycle succeeded |
| `halted` | Sync stopped until a merge is finished by hand. Only a cycle that succeeds, or that finds the merge gone, clears it |
| `offline` | The remote could not be reached. The next cycle tries again |
| `failed` | The last cycle failed for another reason. The next one tries again |
| `unknown` | No cycle has run on this machine, the record is unreadable, or it belongs to another vault |

`reason` is a sentence or null. `runbook` is a URL when somebody has to act, else null.
`last_attempt_at` and `last_success_at` are times or null.

### Items

| Field | Meaning |
| --- | --- |
| `id` | The conflict, `c-…`. It stays the same on every machine and in every list |
| `kind` | `task`, `edit`, `deletion`, `queue`, or `file` |
| `label` | What to call the kind, such as `Lost task` |
| `change`, `unit`, `cause` | As in the [journal](vault-git-sync.md#conflict-journal). `cause` is `queue` for a held change |
| `path` | The note to open. It is the note the block is in now, if that has changed |
| `title` | The first line of the block without its marks, or the path of a file |
| `where`, `parent` | The heading above the block, and the task or bullet it is nested under, or null |
| `line`, `line_role` | One-based line, and what is there: `block` is the block itself, and `insert` means the missing block belongs above that line. Both are null when the place is gone |
| `at`, `host` | When it was recorded, and on which machine. For a held change, `host` is the server that queued it |
| `from`, `kept` | The side that was set aside and the side in the note, `local` or `remote` as seen from the machine that recorded it. A held change is always `remote`. For a `task_loss`, `remote` is the published version that still had the task |
| `note_revision` | Names the note's current text, or null when there is no note |
| `copy` | Vault-relative path of a complete copy, or null |
| `inspect` | A read-only shell command that prints the version behind the change, or null |
| `bulk_safe` | Whether `resolve -A` restores it: it only adds something, in a place that is certain |
| `rows` | The lines to draw |
| `before`, `current`, `set_aside` | The whole block before both changes, in the note now, and as set aside. Each can be null. A null `set_aside` wants the block gone |
| `set_aside_where` | For a move, the heading it wanted, else null |
| `linked_from` | Notes that link to the task |
| `choices` | What [`resolve -c`](#bob-conflicts-resolve) takes: `key`, `label`, `destructive`, and `warning` or null |
| `default` | The `key` to preselect. It never takes anything out of the vault |
| `reason` | Why there is less to choose from than usual, or null |

A row has a `mark`: `+` for a line the set-aside change would add, `-` for one it would take
out, and a space for context. `text` is the line without the block's own indent. `spans` are
the words that differ, as `start` and `end` in UTF-8 bytes of `text`. It is empty when
nothing or everything differs. A whole file has no rows.

The rows compare the change with the block in the note now. A held
[`claim_task` version 2](vault-git-sync.md#queue-records) keeps every later edit, so while it
cannot be made, its rows show only what it does itself: the task it was queued for, before and
after. So does a held `place_task`.

`destructive` choices take something out of the vault or replace it, so a client shows what
they would do before it sends one. A `warning` names a side effect, such as asking an agent
to do a task again. When the tasks it would ask for still have [TODOs](task-todos.md), it
says how many: `Asks an agent to do it again, with 2 TODOs`.

Clients must accept new values of `kind`, `change`, `cause`, `label`, and `key`, and draw a
row they do not know from its `label`, `title`, `rows`, and `choices`. A new field can
appear within schema 1. Removing one, or changing what it means, needs schema 2.

### Answer JSON

`bob conflicts resolve -f json` needs `-R`, and `bob conflicts undo -f json` needs `-r`. Both
come from the list the client shows. They print one object:

| Field | Meaning |
| --- | --- |
| `ok`, `schema_version` | `true` and `1` |
| `dry_run` | Whether this is a preview, with nothing written |
| `label` | What was done, as a sentence without a period, such as `Restored "Order seed trays" in garden` |
| `receipt` | `r-…`, what `undo -r` takes. Null for a preview and for an undo |
| `revision` | The list this answered. A preview says what to send with `-R`. Null for an undo |
| `answered` | One entry per conflict: `id`, `title`, `path`, `choice`, and `line`. `line` is where the block is afterwards, so a client can put the cursor there, or null when it is gone. After an undo `choice` is null |
| `files` | One entry per changed file: `path`, `action` (`create`, `update`, or `delete`), and `rows` as [above](#items). `rows` is empty for a file that is not text |
| `remaining` | How many conflicts are open afterwards |

An error has the shape of [the list's](#json), with the codes under
[When nothing is written](#when-nothing-is-written). After exit code 3 a client reads the
list again and shows what changed. It never repeats the answer by itself.
