# Conflicts: what sync set aside

A **conflict** is one change that is not in your vault although somebody made it, and that
nobody has decided about. `bob conflicts` lists them. The list is read-only: it never
changes a note, a journal, or the Git index.

This page is the contract for the command, its JSON, and what opens and closes a conflict.
How sync decides what to keep is in [Conflict policy](vault-git-sync.md#conflict-policy).
The code is `src/native/conflicts/`.

## What counts

| Source | `cause` | What is listed |
| --- | --- | --- |
| Two machines changed the same thing | `merge` | The change that is not in the note, one row per task, line, or file |
| A note was overwritten with another note's text | `clobber` | The text that was replaced. Your committed version is back in the note |
| A linked task vanished | `task_loss` | The whole task as it was last published |

A task that you took out yourself and that nothing links to is not a conflict. It is listed
under **Recently removed** for 14 days, in case it was a mistake. That needs `--removed`.

A task a merge already set aside is not reported as lost too. Conflicts from before Bob
kept a [journal](vault-git-sync.md#conflict-journal) are not listed.

## When one closes

A conflict closes by itself when its change is in the vault again, by any route: retyped,
pasted, undone in the editor, or synced from another machine. It leaves the list at once.
The next `bob vault-sync` saves that as an answer, so a later edit of the same line does
not bring it back.

Bob looks for the change itself, not for something that resembles it:

| Conflict | Closes when |
| --- | --- |
| A lost task | A task with its title has everything the lost one had, in any note. Later edits are fine |
| An edit | Applying the set-aside edit to the block would change nothing |
| A move | The block is where the move wanted it |
| A deletion | The block is gone |
| A file | The file has the other version's content |

A block ID alone proves nothing. A task that came back without its notes stays open as an
**incomplete task**. When the note, the block, or the saved version is gone, the conflict
stays open and `reason` says what is missing.

If two machines answered one conflict differently before they synced, it opens again and
`reason` names both answers.

## `bob conflicts`

`bob conflicts` is short for `bob conflicts list`.

| Option | Meaning |
| --- | --- |
| `-b`, `--bob-dir DIR` | The vault. Defaults to `BOB_DIR` or `~/bob` |
| `-f`, `--format FORMAT` | `human` (default) or `json` |
| `-r`, `--removed` | Also list tasks removed in the last 14 days |

Exit code 0 means that the list was printed, also when something is open or sync has
stopped. 1 means that the vault or a journal cannot be read, and 2 is a usage error.

A stopped sync comes first, even when nothing is open. With nothing open the command reads
the journals and the sync status, and no notes.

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
| `undo` | The last answer given on this machine that can be taken back, or null: `receipt`, `label`, `at`, and `ids` |
| `items` | The open [conflicts](#items): lost tasks first, then edits, then files, each newest first |
| `removed` | Recently removed tasks in the same shape. Empty without `-r` |
| `warnings` | Journal lines that cannot be read, and other gaps in the evidence |

No command gives an answer yet, so `undo` is always null for now, and `choices` says what
there will be to choose.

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
| `at`, `host` | When it was recorded, and on which machine |
| `from`, `kept` | The side that was set aside and the side in the note, `local` or `remote` as seen from `host`. For a `task_loss`, `remote` is the published version that still had the task |
| `note_revision` | Names the note's current text, or null when there is no note |
| `copy` | Vault-relative path of a complete copy, or null |
| `inspect` | A read-only shell command that prints the version behind the change, or null |
| `bulk_safe` | Whether restoring it only adds something, so that it can be restored together with others |
| `rows` | The lines to draw |
| `before`, `current`, `set_aside` | The whole block before both changes, in the note now, and as set aside. Each can be null. A null `set_aside` wants the block gone |
| `set_aside_where` | For a move, the heading it wanted, else null |
| `linked_from` | Notes that link to the task |
| `choices` | What can be answered: `key`, `label`, `destructive`, and `warning` or null |
| `default` | The `key` to preselect. It never takes anything out of the vault |
| `reason` | Why there is less to choose from than usual, or null |

A row has a `mark`: `+` for a line the set-aside change would add, `-` for one it would take
out, and a space for context. `text` is the line without the block's own indent. `spans` are
the words that differ, as `start` and `end` in UTF-8 bytes of `text`. It is empty when
nothing or everything differs. A whole file has no rows.

`destructive` choices take something out of the vault or replace it, so a client shows what
they would do before it sends one. A `warning` names a side effect, such as asking an agent
to do a task again.

Clients must accept new values of `kind`, `change`, `cause`, `label`, and `key`, and draw a
row they do not know from its `label`, `title`, `rows`, and `choices`. A new field can
appear within schema 1. Removing one, or changing what it means, needs schema 2.
