# Bob vault Git sync runbook

This runbook covers the Bob vault's git-only sync channel between athena, apollo, and
the MacBook. Obsidian Sync is no longer the automation path for `~/bob`.

## Sync cycle

`bob vault-sync` runs one lock-protected reconcile cycle against `BOB_DIR` (`~/bob` by
default). A normal run first checks recovery markers, the worktree (including
untracked files), task-loss candidates, the [note queue](#note-queue), and the remote,
cached, and local `master` SHAs. When those checks prove the vault is current and its Git settings are in place,
vault-sync skips `bob_sync.lock` and atomically updates the status record's attempt and
success timestamps. If it finds work or cannot prove the vault is current, it takes
the lock and runs the full cycle below, which rechecks the vault under the lock. Dry
runs continue through the full cycle. The precheck runs Git without optional index
locks and falls through to the locked cycle if the status record changes after its
snapshot.

The full cycle is:

1. Recover an interrupted merge, rebase, or cherry-pick before doing new work, without
   losing [what was typed into it](#text-typed-meanwhile), and complete a fast-forward
   whose index and worktree were updated before a Git lock prevented `HEAD` from moving.
2. Read `git status --porcelain`; only stage when there are local changes.
3. Restore tracked Markdown notes emptied to 0 bytes from `HEAD`
   (see [Emptied notes](#emptied-notes)), then detect displaced-plus-foreign-identity
   rewrites of tracked notes and quarantine them
   (see [Clobbered notes](#clobbered-notes)) before staging. Also look for task
   block IDs this host removed and report confirmed losses (see [Lost tasks](#lost-tasks)).
   Dry runs report what they would do and write nothing.
4. Refuse any file at or above 95 MiB before staging, and warn at or above 50 MiB.
5. Commit staged local changes with a generated `vault(<host>): ...` message, unless
   `--message` supplies one.
6. Check `origin/master`, fetch only when needed, fast-forward or merge, and retry a
   fast-forward blocked by a Git lock. Merge notes block by block, audit the result for
   missing tasks, and record every change that could not be kept in the merge commit
   (see [Conflict policy](#conflict-policy)).
7. On the enrolled machine, make the changes servers have queued
   (see [Note queue](#note-queue)).
8. On a machine listed for agents, touch one file if steps 1, 6 or 7 brought in a change
   to a task of an agent (see [Agent task marker](#agent-task-marker)).
9. Push, retrying bounded non-fast-forward races. Every retry repeats steps 6 to 8.
10. Write the status record used by `bob vault-sync status`.

The command shares the `bob_sync.lock` maintenance lock with `bob nightly`, live
`bob task reconcile` and `bob task tidy -a` runs, `bob task reroll`,
`bob task move`, writing `bob ref scan`, `bob ref rename`, and `bob areas sync`,
`bob projects sync`, `bob ideas sync`, `bob ideas enable`, `bob ideas disable`, `bob notebooks sync` / `bob notebooks create`, so
background sync, nightly maintenance, task-status writes and task-block tidying,
reroll re-rolls, writing scans, and reference renames do not mutate the vault
concurrently. A mutating `bob ref scan` takes `bob_sync.lock` then `scan.lock`
and holds both through intake and note writes after unlocked planning; a
converged no-work scan takes neither lock. Writing scans never sync. `bob ref rename`
already uses that same lock order. `bob task reroll` holds the maintenance lock
across a sync-sandwiched scoped commit: it runs a vault-sync cycle, writes only
the re-rolled notes, commits exactly those notes as one `bob task reroll`
commit, then runs a second vault-sync cycle. See
[randomize.md](randomize.md#git-and-vault-sync). `bob task move` follows the
same sync-sandwiched scoped-commit pattern while repairing references to moved
task blocks. Its dry run skips the lock and every Git operation; `--offline`
keeps the lock and local scoped commit but skips both sync cycles. See
[`task-move.md`](task-move.md).

Every Git command bob runs for vault work disables detached auto-maintenance with
`maintenance.autoDetach=false` and `gc.autoDetach=false`. Git's detached maintenance
child can hold `.git/HEAD.lock` while a later vault operation updates refs; running
maintenance in the foreground keeps those operations serialized.

Each locked vault-sync cycle also enables any missing local performance settings:
`core.untrackedCache=true` and `fetch.writeCommitGraph=true`. It never enables Git's
fsmonitor: bob creates notes through a hard link, and on macOS Git's fsmonitor never sees
such a note deleted, so the deletion would never sync. A vault whose local
`core.fsmonitor` is `true`, as earlier bob versions set it on macOS, is reset to `false`
and its fsmonitor daemon is stopped. A non-boolean `core.fsmonitor`, such as a hook
path, is left alone. The cycle logs each setting only when it changes it. A clean vault
with a setting to change takes one locked cycle to apply it; later idle runs use the
lock-free check.

Set the same options in each vault repository for Git commands that bypass bob. Run on
athena, apollo, and the MacBook:

```bash
git -C ~/bob config maintenance.autoDetach false
git -C ~/bob config gc.autoDetach false
```

## Vault Git root

Bob commits, syncs, and files inline intake only in a vault that is its own Git
repository: the canonical `BOB_DIR` must be the canonical `git rev-parse --show-toplevel`.
A symlinked vault path and a linked worktree both pass. A vault directory with no `.git`
of its own that sits inside another checkout, such as a scratch vault under a project
repository, is local-only, and no Bob command commits to, stages in, or pushes that
checkout:

- `bob vault-sync` refuses with
  `Bob directory is not its own Git repository: <vault> sits inside <repo>; nothing committed or pushed`.
- `bob snapshots keep` and `bob prose snapshot` keep the version, report `"sync": "not_git"`, and warn
  `vault is not its own Git repository; kept locally, nothing committed`.
- Inline intake leaves the printed PDF queued in `xlib/` with reason `not_a_worktree`.
- Every other write that would commit either refuses, as `bob ref rename` does, or keeps
  its files on disk and commits nothing.
- `bob ref doctor` reports `git: fail (vault is not its own Git repository)`.

Check a vault with `git -C ~/bob rev-parse --show-toplevel`; it must print the vault
itself.

## Conflict policy

When both hosts have commits the other lacks, vault-sync runs `git merge --no-commit` and
settles the result before it commits. Fast-forwards and histories that are only ahead
never get a merge commit.

**Notes merge by block.** For a Markdown note both sides changed, vault-sync compares the
base, local, and remote versions task by task instead of line by line. A block is a task
with its children, a list item, a heading, a property, a code fence, or a paragraph.

- Changes to different blocks are all kept, including two insertions at the same place.
- Different changes to one task are combined when they touch different fields, words, or
  children. A task closed on one host and given a child on the other is both.
- A task that one side moved and the other edited is moved and edited.
- When one host [demotes a task](task-demote.md), compatible edits to the words
  and notes follow the row. A new priority or status that the row cannot carry
  conflicts with the demotion. The winning version keeps its position and the
  conflict journal records the other version.
- Log entries from both hosts are kept, newest first. In an
  [Agent Log](task-anatomy.md#agent-log) each agent has one entry. If both hosts logged the
  same run, one entry stays whole. The other is set aside if it says something else, but not
  if only its stamp differs.
- Generated rows, such as the `⚪ N open` counts line, never conflict. The merge rebuilds them.
- Two changes to the same words, two different moves, and a deletion against an edit
  cannot both be kept. One stays in the note and the other is **set aside**. A deletion
  is always the one set aside, so the task stays.

**Whose change stays.** The `notes.servers` key in
[`config.yml`](reference/configuration.md#notes) lists the server host labels, such as
`[athena, apollo]`. A label is the short hostname in lowercase, as in the vault's
`vault(<host>):` commit subjects.

| `notes.servers` | On a listed host | On any other host |
| --- | --- | --- |
| Unset, null, or `[]` (default) | — | The remote version stays; local insertions come first |
| Set | The remote version stays and comes first | The local version stays and comes first |

Once it is set, the Mac's work stays on every host, so set the same list everywhere.
Vault-sync warns about an invalid value and merges as if the key is unset. The remote can
hold another server's work, so logs say `local` and `remote`, not the name of a machine.

**Whole files.** These conflicts keep one complete version and save the other as a copy
under `_conflicts/`:

| Conflict | Kept in place |
| --- | --- |
| A note the block merge refuses, such as one with twin tasks it cannot tell apart | The preferred version. The warning gives the reason |
| A file both sides added | The preferred version |
| A Canvas, Base, binary, or other non-Markdown file | The preferred version |
| A file one side deleted and the other changed | The changed file, on either side. The deletion is recorded |

**Keep import records settle themselves.** See
[Google Keep import history](#google-keep-import-history).

**Every merge is audited.** Git can merge a note without a conflict and still lose a task,
or keep it twice after two moves. Before committing, vault-sync compares the tasks in all
changed notes with both parents. It looks for a missing task in every other changed note
first, so moving or archiving a task is not a loss, and a deletion only one side made is
respected. If Git lost or doubled a task, the note is merged by block instead. What is
still missing is recorded one task at a time. So is an edit left behind because the other
side moved the task to another note.

**Nothing is dropped silently.** Each change that is not in the result gets:

- one event in the [conflict journal](#conflict-journal);
- a complete copy of the version it came from, under `_conflicts/`;
- one line in `_conflicts/sync_conflicts.md` with the note, the side, the task title, and
  the change ID.

They are committed in the merge commit itself, force-added even when `.gitignore` covers
them. A note that merged completely needs no copy. It gets a
`merged by block; nothing set aside` line, and the status record lists it under
`auto_merged`.

Each one is then an open [conflict](conflicts.md): `bob conflicts` lists it, and a
[notification](conflicts.md#notifications) names it and comes back every two hours until
the change is in the vault again. Complete merges never notify.

**Saving during a sync is safe.** If a note is saved while the merge runs, vault-sync undoes
the merge around the saved text, commits it, and merges again. After three such retries
in one cycle it stops with an error, and the next cycle tries again. Text saved over
conflict markers cannot be merged without spreading them, so it is set aside as a
[conflict](conflicts.md) with a complete copy, and the merge goes on.

Rejected alternatives: `git merge -X theirs` keeps local non-conflicting hunks but drops
the conflicting ones, which leaves half-applied gestures such as a `merged into` link to
a task that no longer exists. A vault-wide `merge=union` attribute would keep both the
old and new version of an edited line. Setting aside the whole local note for one
conflicting hunk, as earlier versions did, dropped unrelated tasks along with it.

A whole-note clobber uses the same copy directory, log, and journal: the working-tree bytes
are quarantined and recorded, `HEAD` is restored in place, and the cycle continues so
the restore, copy, log, and event commit together. The conflict directory is excluded from Bob's vault walkers, the
Tasks global query, and Dataview's excluded folders, so copies do not appear in task
dashboards.

After a conflict, verify:

```bash
git -C ~/bob status --short
rg -n '<<<<<<<|=======|>>>>>>>' ~/bob
bob vault-sync status --json
```

Unhandled conflicts leave the merge aborted and the status record's `last_error` set. Do
not use `reset --hard`, force-push, or `-X ours/theirs` to clear the vault. When the
remote is unreachable (`git ls-remote`, `fetch`, or `push` fails with a transport
error), the status record also sets `last_error_kind: "network"`; `bob vault-sync`'s
own exit code and output are unchanged.

### Lost content after a conflict

`bob conflicts` lists what is still missing, with the lines that differ.
[`bob conflicts resolve`](conflicts.md#bob-conflicts-resolve) puts a change back or leaves the
note as it is, and `bob conflicts undo` takes that back. A change you put into the note by
hand leaves the list too.

For an older change, start from the log line. It names the note, what was set aside, and
the change ID:

```text
- <ts> <note> set aside local edit of "<title>" ^<block-id> -> _conflicts/<copy> [c-…]
```

The event holds the exact text: `before` is the block both sides started from, `current`
is what the note has now, and `proposed` is what was set aside. A null `proposed` means
that side wanted the block gone.

```bash
bob vault-sync
jq 'select(.id == "c-…") | {path, change, before, current, proposed, moved_to}' \
  ~/bob/_conflicts/journal/*.jsonl
# put what you still want into the note, then:
bob vault-sync
```

When `moved_to` is set, the task now lives in that note, so make the edit there. To see
the change in context, compare the note with the copy:

```bash
git -C ~/bob diff --no-index -- <note> _conflicts/<copy>
```

Re-apply only the change you want. Copying the whole file back would revert everything
the other host did since. The MacBook edits the vault live, so keep the window short:
sync, edit, then sync again right away. Leave the copy, the log line, and the event in
place as history.

### Conflict journal

`_conflicts/journal/<host>.jsonl` records every change a merge set aside, every clobbered
note, all text typed into an unfinished merge, every lost task, and what became of each.
Each host appends to its own file, and readers combine all of them. Vault-sync writes an
event before the commit it belongs to and commits it with that. A retry after a crash or a
rejected push finds the change on record and does not add it again. A journal is committed
even when `.gitignore` covers it, also one that another command wrote.

One line is one event. `opened` records a conflict, and `removed` a task that was taken out
on purpose. Both have these fields:

| Field | Meaning |
| --- | --- |
| `v`, `ts`, `host`, `kind` | Format version `1`, time, the host that recorded it, and `opened` or `removed` |
| `event` | ID of this event (`e-…`) |
| `id` | ID of the change (`c-…`). The same change keeps its ID when a merge is retried |
| `incident` | ID of the merge or the loss (`m-…`), shared by everything recorded with it |
| `cause` | `merge`, `clobber`, `interrupted` for [text typed into an unfinished merge](#text-typed-meanwhile), `task_loss`, or `queue` for a [queued change](#held-changes) that could not be made |
| `path` | The note the change belongs in |
| `change` | `edit`, `move`, `deletion`, `addition`, `missing` (a task that is nowhere in the result), `file`, or `file_deletion` |
| `unit` | `task`, `item`, `heading`, `property`, `fence`, or `text`; null for a whole file |
| `title`, `block_id` | What to call the block, and its `^id` or null |
| `from`, `kept` | The side set aside and the side in the note: `local` or `remote` |
| `base`, `local`, `remote` | Each version's `commit`, `path`, `blob`, and `host`. `blob` is null when the file did not exist, `commit` is null for text that was only on disk, and `host` is null when the commits do not name one machine |
| `result` | The blob at `path` afterwards, or null |
| `before`, `current`, `proposed` | First `line` and exact `text` of the block in the base, in the merged note, and as set aside. Each can be null |
| `anchor`, `proposed_anchor` | `headings`, `parent`, `after`, and `before` around the block, in the result and in the set-aside version |
| `copy` | Vault-relative path of the complete copy, or null when that side deleted the file |
| `moved_to` | `path` and `line` of the task when it moved to another note, else null |
| `supersedes` | IDs of earlier, unpublished versions of the same edit that this one replaces |
| `operation` | The queued change this is about, `q-…`. Only with cause `queue` |

Read an exact version with `git -C ~/bob cat-file -p <blob>`.

For a clobber, `local` is the text that was on disk and `remote` the restored `HEAD` version.
The same goes for `interrupted`. Its `base` is the version both sides started from, or the
one in `HEAD` when Git no longer had it, and `result` is null, because the merge was not
finished yet.
For a lost task, `base` and `remote` are the published version that had it, and `local`
is the note without it.

`answered` closes a change, and `reopened` takes an answer back. Beside the first six fields
they have:

| Field | Meaning |
| --- | --- |
| `id` | The change this is about |
| `after` | The last events the writer had seen about it. Two answers that do not name each other were given independently. If they differ, the conflict is open again |
| `answer` | The chosen `key` of [`choices`](conflicts.md#items), or `fixed` when vault-sync found the change in the vault again. Always there on `answered` |

A change that a crashed merge had only half recorded is never marked `fixed`: vault-sync
waits until both sides of the merge are in the history.

`applied` says what one run of `bob conflicts resolve` wrote, and `undone` that it was taken
back. They are in the commit that has the notes and the answers:

| Field | Meaning |
| --- | --- |
| `id` | The receipt, `r-…` |
| `label` | What was done, on `applied` |
| `changes` | `id` and `event` of each `answered` line that belongs to it, on `applied` |
| `files` | For each written file its `path`, the blobs `before` and `after`, and what undo needs: `back` has the replaced bytes, or null when the file goes back as a whole. `took_out` lists the block IDs the answer deleted. On `applied` |

A Bob that does not know a kind of event skips it.

Vault-sync joins two copies of a journal, of a `.bob/note-queue/` stream, or of
`sync_conflicts.md` itself, so these files need no `.gitattributes` rule and are never
set aside. When both hosts changed the same file, it joins the events by ID. If a line
cannot be read, one side changed an event both had, or one ID has two different contents,
the cycle stops with `refusing to merge <path>: <reason>` and changes neither copy.
Compare the two, correct the damaged line on the host that has it, and sync again:

```bash
git -C ~/bob diff HEAD origin/master -- _conflicts/journal
```

## Note queue

Two machines that edit one note between syncs are what conflicts are made of. A server can
therefore leave a change to a note for the Mac to make: it appends the change to
`.bob/note-queue/<host>.jsonl`, and vault-sync on the one **enrolled** machine makes it.
Every machine reads all streams and writes only its own.

Two things on a server use it. `bob agents anchor`, a claim, `bob agents refuse`, and
`bob agents place` queue what they change in a task; [Queued dispatch writes](agents.md#queued) is their side of it.
Reference intake queues the [reading task](highlights-ref-sync.md#queued-reading-tasks) of a
reference that it files. All other commands still write notes directly. The code is
`src/native/note_queue/`.

### Enrollment

```bash
bob vault-sync enroll      # once per vault, on the Mac
```

This gives the machine a random ID, because the Mac's host name changes with its network.
The ID stays in `${XDG_STATE_HOME:-~/.local/state}/bob-cli/note-queue/`, one per vault. The
next sync publishes it with the types of change this Bob can make. The machine starts with
the sync after that, once it has seen its enrollment on the remote.

- `notes.servers` in the [configuration](reference/configuration.md) names the machines that
  queue. A listed machine cannot enroll, and a machine that is not on the list has no right
  to make changes because of that.
- A server starts to queue a type of change once an enrolled machine has said that it can make
  it. Until then it writes the note itself. It queues the newest
  [version](#queue-records) which that machine can make, so an older Bob there gets
  changes it knows. A [picked machine](agents.md#place) is never written directly: until the
  enrolled machine can make `place_task`, the server refuses to pick.
- A second machine is refused. `--replace` takes over. When two machines enrolled without
  knowing of each other, neither makes changes until one of them runs `enroll --replace`.
- A new host name or an updated Bob is published by the next sync. Changes pause for that
  one cycle.
- The enrolled machine needs the same [`agents:` machines](agents.md#writer-pin) as the servers.
  It checks which of them a request belongs to before it makes a dispatch change.

### Turning it on

Every machine needs a Bob that can read and make queued changes before the first one is
queued. Go in this order, and stop where a machine is asleep or still has an older Bob. Until
step 4 everything is written directly, as before.

1. Update Bob on the Mac and on every server, and let each one sync.
2. On the Mac, run `bob vault-sync enroll`, then `bob vault-sync` twice.
3. On every server, sync and run `bob vault-sync status`. `note_queue` must name the Mac as
   the enrolled machine, with `anchor_task`, `claim_task`, `place_task`, `refuse_task`,
   and `insert_reading` among the changes it can make.
4. Set `notes.servers: [athena, apollo]` in the configuration of every machine.
5. Claim a task or file a reference on a server. After the Mac's next sync its change is in
   the note, in a commit that starts with `queue(`, and `pending` is 0 everywhere.

A claim lands on a task that was edited meanwhile once the enrolled machine lists `claim_task`
with version 2. No setting is needed for that.

To turn it off, remove `notes.servers` on every machine. Nothing new is queued then, and the
enrolled Mac still makes what is on its way. Servers then write claims straight into the notes
again. Do that also before
[going back to an older Bob](#going-back-to-an-older-bob).

### How a change is made

After each merge with the remote and before each push, vault-sync makes every change whose
turn it is. This also happens when there was nothing to merge, and an idle vault is not
skipped while a change is waiting.

A change waits for the ones in its `after`. Beyond that, changes from one server are made in
the order of `seq`, whatever its clock said. Each is made on top of the task as it is now, so
edits to its other lines and to other tasks stay. It follows a task that has moved to another
note. The note and a `delivered` line land in one commit, `queue(<host>): …`. After a crash
both are there or neither is.

| What is in the way | What happens |
| --- | --- |
| The note already has the change | It counts as delivered |
| The note was saved a moment ago, or the commit failed | The next sync tries again |
| The type or version is new to this Bob | It stays queued until Bob is updated there, and [status](#when-nothing-moves) says so |
| `agents.writer` is not set on this machine, or its `agents:` settings are wrong | Dispatch changes stay queued until that is fixed |
| The task is gone or closed, or its ID is not unique | It is [held](#held-changes) |
| The same words were edited | An `edit_task` is held |
| The task asks for something else than before | A claim is made on the task as it is now, and every edited word stays. An anchor, a refusal, and a version 1 claim are held |
| The block names a machine before a picked one arrives | The pick counts as delivered, and the name stays |
| The block says neither `@auto` nor a machine when a picked one arrives | It is held |
| A dispatch change, and the task went to another machine, got another agent, or looks the same as a different number of tasks than before | It is held |
| The new block ID of a task for an agent is taken, or the agent note is gone or about another request | It is held |
| The ID of a new reading task is taken | The task gets another one, and its reference says so in the same commit |
| A reading task was added in the meantime | That one is taken over |
| The reference of a new reading task is gone, or its note is gone, finished, or no area or project note any more | It is held |
| The push was rejected, and the merge that followed took the change out | It is held, unless that merge set the same task aside |

Nothing ever turns into a direct write because it took too long.

### Held changes

A change that cannot be made safely is an open [conflict](conflicts.md) with cause `queue`.
Changes that follow it wait, and everything else goes on. Answer it on any machine:

- `retry` lets the next sync of the enrolled machine make it. It is offered once the change
  can be made, for example after you reopened the task.
- `dismiss` drops the change and the ones that follow it, also one that arrives later.

Making the edit by hand also settles it. `bob conflicts undo` takes either answer back, until
the change is in its note.

A reference without its reading task cannot stay on the reading list. `dismiss` therefore
also sets its `status:` to `abandoned`, or back to `read` when it was to be read again, and
no scan adds the task after that. When another reading task of it is open, the status stays.

### When nothing moves

`bob vault-sync status` shows the enrolled machine, what it can make, and each change that is
still on its way. It warns, with what to do, when:

- changes are queued and no machine is enrolled, or several are
- Bob on the enrolled machine is too old for a change
- that machine has synced since a change was queued, half an hour or longer ago, but did not
  make it. Bob there may have been downgraded
- that machine has not picked up a change for a day
- `notes.servers` lists the enrolled machine

The enrolled machine also sends a [notification](conflicts.md#notifications) when it competes
with another one, when its Bob is too old, or when an error has kept it from making a change
for half an hour.

### Queue records

Each line has `v`, `ts`, `host`, `kind`, and `event`, an ID. A Bob that does not know a kind
skips it.

| Field of `queued` | Meaning |
| --- | --- |
| `event` | The change, `q-…`. A server that queues the same change again gets the same ID, in any version |
| `seq` | Counts the changes of this host |
| `after` | IDs of changes that have to be in the notes first. Every pending change to the same task is one. Among equal tasks without an ID, so is every pending change to any of them |
| `target` | `path` of the note, and `block`, the task's `^id` without the caret. `block` is null for a refusal under a task without an ID |
| `operation` | `type`, `v`, and what that version needs |

`claim_task` has versions 1 and 2, and every other type has version 1. All but
`insert_reading` have `before` and `after`: the task with everything under it, as it was and
as it should be.

| `type` | What it does | Other fields |
| --- | --- | --- |
| `edit_task` | Turns the task into `after`. `before` is also the condition, because an edit to the same words holds the change | |
| `anchor_task` | Gives the task the block ID in `target` | `intent_digest`, `twin` |
| `claim_task` | Links the agent, raises the lane, and logs the pickup | `intent_digest`, `request`, `bead`, `agent_note`, `link`, `replaces`, `pickup` |
| `place_task` | Writes `machine` where the task's `sase` block says `@auto` | `intent_digest`, `machine` |
| `refuse_task` | Makes `row` the task's only refusal row, or removes the row when `row` is null | `intent_digest`, `twin`, `row` |
| `insert_reading` | Adds the reading task of a reference under the block ID in `target` | `block`, `reference`, `reading`, `preferred_id`, `is_reopened`, `creates_note` |

The four for agents are the same edit again on the task as it is now, with the ID, the link,
and the time that the server reported. `intent_digest` is [what the task asked for](agents.md#requests)
when the change was queued:

- `anchor_task` and `refuse_task` are held when the task asks for something else by now. An
  anchor needs the text to tell equal tasks apart.
- `claim_task` version 2 does not look at it. The task is known by its block ID, and its agent
  has been started, so an edit is no reason to ask. All other conditions stay: the ID is
  unique, the task is open and still belongs to that server, no other agent was linked, and
  the agent note is about this request.
- `claim_task` version 1 has the same fields and is held like the other two. Servers queue it
  while the enrolled machine knows no newer one. One that is on its way when Bob is updated
  there stays a version 1 claim.
- `place_task` does not look at it either. The task is known by its block ID, has to be open,
  and has to say `@auto`. It is the only change that may touch a `sase` block, and it changes
  the one word. A block that names a machine by then needs no change.

| Field | Meaning |
| --- | --- |
| `twin` | `occurrence` and `of`: which one is meant, counted from 0, and how many tasks without an ID ask for the same. In `refuse_task` it is null when `target` has a block |
| `agent_note` | The note about the agent. The server writes it, together with the change |
| `replaces` | The agent notes the task linked, without `.md`. Their links go |
| `pickup` | `stamp` and `entry`, the time and text of the Work Log line |
| `block` | The new task with its ID, its birth time, and everything under it |
| `reference` | The path of the reference note |
| `reading` | `root_stem` and `number` when this is a later reading, else null. A new ID says so too |
| `preferred_id` | The ID the task had when it was last open, or null |
| `is_reopened` | It is read again, so a finished reading does not count as its task |
| `creates_note` | There was no such note, as with an unused inbox, so the task starts it |

When the task has moved to another note, the commit that makes a claim also points the agent
note there.

| Kind | Fields |
| --- | --- |
| `delivered` | `id` of the change, `after` with the last events about its conflict, the `installation` that made it, and the `path` of the note |
| `enrolled` | `installation`, `operations` with the versions of each type it can make, and `after` with the enrollments this one replaces |

### Going back to an older Bob

An older Bob keeps the streams and syncs them, but makes no queued changes. Before you
downgrade any machine:

1. Take the servers off `notes.servers`, on every machine. They stop queueing. A direct write
   to a note with a change still on its way is refused.
2. Sync the enrolled machine until `bob vault-sync status` shows `pending: 0`. Answer what is
   held.
3. Sync every machine, so each has the outcomes.

## Halted sync

If vault-sync encounters the same interrupted merge after it already aborted and retried
that merge once, it stops before changing the vault again. `last_error` starts with
`halted:`, and `halted_merge_head` records the SHA that triggered the halt. Later cycles
keep halting on the same in-progress merge until it is resolved by hand.

Inspect the merge and fix its cause:

```bash
git -C ~/bob status
```

Then either finish the merge or abort it:

```bash
git -C ~/bob add <resolved-paths>
git -C ~/bob commit --no-edit
# or, if the merge should be discarded:
git -C ~/bob merge --abort
```

Never use `reset --hard` or force-push. A successful later vault-sync clears the breaker
fields. A cycle that fails for another reason first, such as an unreadable Git config,
leaves `halted_merge_head` set while the merge is still in progress. `bob conflicts` shows
the halt with this section's address, even when nothing is in conflict.

### Text typed meanwhile

A halted sync touches no note, so what you type stays where it is until you commit it.
`git merge --abort` throws it away. Copy it out first if you want to keep it.

Before that, when vault-sync itself takes back an unfinished merge, rebase, or cherry-pick,
it compares every edited note with what Git can have written there: the merged text with its
markers, either side, their common version, and `HEAD`. Anything else was typed. It is saved
as a [conflict](conflicts.md) with a complete copy, and only then does Git take the merge
back. When the finished merge says everything the text does, that conflict closes in the
same cycle and nobody is notified. Where nothing was typed, no copy is made.

Vault-sync takes a note that you have staged with `git add` for merged, and does not save it.
Commit a merge that you finish by hand right away.

New journal lines wait in `.git/bob-conflict-journal.jsonl` while Git takes the merge back. If
sync dies at that moment, the next cycle puts them into the journal.

## Clobbered notes

Vault-sync flags a tracked `.md` note when the working tree looks like another live note
was saved over it. Added, deleted, renamed, and untracked paths are skipped, as are
`_conflicts/`, `done/`, `_templates/`, dot-directories (`.bob/`, `.obsidian/`, `.trash/`),
and canonical daily notes (`YYYY/YYYYMMDD*.md`).

A note A is flagged only when both hold:

1. **Displaced.** `HEAD` has at least 5 distinct non-blank lines, and at least 50% of
   them are absent from the working tree.
2. **Foreign identity.** Some other live note B matches at least one of:
   - A's working-tree frontmatter `created:` differs from `HEAD` and equals B's
     `created:`.
   - A's working-tree `^prj` task line differs from `HEAD` and is identical (trimmed) to
     B's.
   - At least 3 task block IDs (excluding `prj`) on A's working-tree task lines are
     absent from `HEAD` and present on task lines in B.

Legitimate rewrites do not match: a task move leaves the IDs, deleting half a note has
no foreign identity, a new-note copy is added rather than modified, and a single
duplicated task is one ID.

On a match, vault-sync writes the working-tree bytes to a conflict copy under
`_conflicts/`, records them in the [conflict journal](#conflict-journal), and only then
restores the `HEAD` blob into A. It appends `_conflicts/sync_conflicts.md` with the matched
note and evidence, prints a red warning on stderr even under `-q`, and records `clobbers`
for this cycle plus a capped `recent_clobbers` (last 10) on the status record. The
replaced text is an open [conflict](conflicts.md), and is
[notified](conflicts.md#notifications) like any other.
Dry runs print `would quarantine A (matches B: evidence)` and change nothing.

Look at `_conflicts/sync_conflicts.md` and `bob vault-sync status` (human panel in red,
and `--json`). Copying the conflict copy back alone does not undo a false positive:
`HEAD` still holds the pre-quarantine note, so the next cycle sees the same
displaced-plus-foreign-identity signature and quarantines the same bytes again.

To accept the quarantined bytes after review, answer the conflict. The answer commits
them, so they are the new `HEAD` and sync does not quarantine them again:

```bash
bob conflicts                                            # what was replaced, and its ID
bob conflicts resolve -i <id> -c restore -d              # the whole difference, and a revision
bob conflicts resolve -i <id> -c restore -R <revision>
```

It is refused when the note has changed since sync restored it. Other edited and staged files
stay as they are. `bob conflicts undo` brings the restored version back.

If a clobber was already committed:

1. Find the commit with `git -C ~/bob log -p -- <note>`.
2. `git show <commit>^:<note> > <note>`; never `git revert` a mixed vault commit.
3. `bob task reconcile --dry-run`, then live, to drop stale LINKED FROM / BLOCKS
   mirrors.
4. `bob ref scan --dry-run`.
5. `bob vault-sync`.

## Emptied notes

Vault-sync restores a tracked Markdown note (`*.md`) that was truncated to exactly
0 bytes instead of committing the empty blob. Deleted, renamed, and untracked paths
stay out of scope (deleting a note remains legitimate), as does whitespace-only
content. Only `_conflicts/` is excluded: canonical daily notes (`YYYY/YYYYMMDD*.md`),
`done/`, and every other directory are in scope.

A path is flagged only when all of these hold:

- Its porcelain status is modified (` M`, `M `, `MM`).
- Its `HEAD` blob is non-empty.
- Its working-tree file is exactly 0 bytes.

When a candidate's mtime is younger than about 3 seconds, vault-sync polls about
every 250 ms until that grace has passed. A note that refills during the grace is
treated as a normal change and commits. A note that stays empty is re-checked at 0
bytes immediately before acting, then restored in place from the `HEAD` bytes with
an atomic temp-file plus rename.

There is no conflict copy, because there is nothing to keep. Vault-sync appends a
line to `_conflicts/sync_conflicts.md`, for example
`- <ts> <path> emptied to 0 bytes -> restored from HEAD <short-sha> (<N> lines)`,
and force-adds the log. It records a `ClobberRecord` with `action:
"restored_emptied"` in `clobbers` and the capped `recent_clobbers`, prints a red
stderr warning even under `-q`, and sends the best-effort desktop notification
(`BOB_VAULT_SYNC_NOTIFY=0` suppresses it). The human status panel shows the path
with its `restored_emptied` action and evidence. Dry runs print
`would restore emptied <path>` and write nothing.

The check runs before the clobber and task-loss scans, so those scans see the
restored note. Canonical daily notes are covered here even though the clobber
detector skips them: an empty daily note has no foreign identity to match, but its
empty-blob signature is unambiguous. A torn staging read is covered by a second
pass: after staging, vault-sync inspects the index for a staged empty blob whose
`HEAD` blob is not empty, applies the same settle step, re-stages a refilled note,
and otherwise restores it and stages the result back to `HEAD`.

To blank a note on purpose, delete it, or commit the empty note while the maintenance lock
is held, so that no `bob vault-sync` runs in between:

```bash
git -C ~/bob status --short
lock="${BOB_VAULT_SYNC_LOCK_FILE:-${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock}"
flock -w 120 "$lock" bash -c ': > ~/bob/<note> && git -C ~/bob add -- <note> && git -C ~/bob commit -m "vault: blank <note>" -- <note>'
```

## Lost tasks

Before committing, vault-sync compares task block IDs in changed Markdown notes between
the cached `origin/master` tip and this host's working tree. Remote-only changes are
outside this scan. `_conflicts/`, `lib/`, `.bob/`, and the always-excluded note
directories are skipped. An ID is not a loss when it still appears on a task line
anywhere in the worktree, so moving a task or archiving it under `done/` is safe.
A local [demotion](task-demote.md) also accounts for the old task when its
commit names the source and the destination row still carries the recorded ID.
A link left pointing at a vacated address is still reported.

A removed ID is reported as **linked** while a current wikilink still resolves to that
task's note: `[[note#^id]]`, `[[note.md#^id]]`, an aliased `[[note#^id|label]]`, or a
same-note `[[#^id]]` in the removed note. A link that only shares the ID — an unrelated
local `[[#^id]]`, or `[[other#^id]]` — is not inbound. Ambiguous note paths are not
guessed into a newly broken link. An **unlinked** loss is a vanished task that was
open (`[ ]`, `[/]`, `[*]`, or `[?]`) and has no current inbound links. Links that
already dangled at the base are not reported. Candidates remain pending in the status
record until a later sync at least 30 seconds after first sight confirms the task is
still absent and, for linked losses, still linked. If the task returns before then,
the pending candidate is dropped. The guard only reports: it never edits a note or
blocks the commit. If a confirmed loss cannot be recorded, it stays pending and the next
cycle tries again.

This guard covers edits made on this host. Tasks a merge leaves out are caught by the
[merge audit](#conflict-policy) instead. A task that is an open [conflict](conflicts.md)
already, that an unpushed merge recorded, or that an answer to a conflict took out, is not
reported here a second time.

Confirmed losses appear in `task_losses` for that cycle and in the capped
`recent_task_losses` history in `bob vault-sync status --json`; the human status panel
lists recent losses too. Each is appended to `_conflicts/sync_conflicts.md` with its
base commit, task line, inbound-link paths, and a `restore_hint`. The
[conflict journal](#conflict-journal) gets the whole block. A linked loss is an open
[conflict](conflicts.md) and is notified like one. An unlinked loss is only listed under
Recently removed, by `bob conflicts --removed`, and never notifies. A lost child of a
lost task is part of its parent's block, not a second event. Dry runs print would-report
lines without changing the status record, notes, journal, or conflict log.

To restore a reported task, use its `restore_hint` to inspect the exact source line,
then re-apply that task in its original note and position. Review the current note and
its children before copying anything back, so later edits are preserved. Commit the
restoration through vault-sync:

```bash
bob vault-sync status --json
# Run the restore_hint shown for the loss, then review and restore the task line.
bob vault-sync
```

A lost [Event Task](gcal.md#sync) (a synced calendar row in a daily note's
`## Events` section) is restored from Google instead of by hand. On the `gcal.writer`
host, `bob gcal sync -F` (add `-D YYYY-MM-DD` for another day) rewrites that day's Events
and MEET links as on a first sync, reusing the lost row's block ID so its links resolve
again. The reset also returns your time, title, badge, and `[root::]` edits on that
day's other synced rows to Google's values, so preview it with `-d` first. See
[Reset a day](gcal.md#reset-a-day-f).

## Credentials

athena and apollo each use a repository-scoped read-write deploy key at
`~/.ssh/id_bob_vault` (`bob-vault-sync@athena` and `bob-vault-sync@apollo`) and point
the vault remote at the `github-bob` host alias:

```sshconfig
Host github-bob
  HostName ssh.github.com
  Port 443
  User git
  IdentityFile ~/.ssh/id_bob_vault
  IdentitiesOnly yes
  AddKeysToAgent no
  ControlMaster auto
  ControlPath ~/.ssh/cm-%r@%h:%p
  ControlPersist 10m
```

The MacBook uses its normal `github.com` identity with the same ControlMaster settings.
Verify unattended access without a warm shell environment:

```bash
env -i HOME=/home/bryan PATH=/usr/bin:/bin git -C ~/bob ls-remote origin master
ssh apollo 'env -i HOME=/home/bryan PATH=/usr/bin:/bin git -C ~/bob ls-remote origin master'
ssh hypnos 'env -i HOME=/Users/bbugyi PATH=/usr/bin:/bin:/usr/local/bin git -C ~/bob ls-remote origin master'
```

## Background triggers

athena and apollo each run the same user systemd service. On athena:

```bash
systemctl --user status bob-vault-sync.service
systemctl --user enable --now bob-vault-sync.service
systemctl --user disable --now bob-vault-sync.service
journalctl --user -u bob-vault-sync.service -n 80
```

On apollo, prefix the same commands with `ssh apollo`:

```bash
ssh apollo 'systemctl --user status bob-vault-sync.service'
ssh apollo 'systemctl --user enable --now bob-vault-sync.service'
ssh apollo 'systemctl --user disable --now bob-vault-sync.service'
ssh apollo 'journalctl --user -u bob-vault-sync.service -n 80'
```

The unit executes `~/bin/bob_vault_sync_watch`, which waits on inotify with a 15-second
timeout, debounces briefly, then runs `bob vault-sync -q`. That inotify wait requires
`inotify-tools`. When `inotifywait` is missing, the watch script silences the error and
the loop degrades to a roughly 5-second poll that still runs `bob vault-sync -q` each
pass.

The MacBook runs the LaunchAgent at
`~/Library/LaunchAgents/com.bbugyi.bob-vault-sync.plist`:

```bash
ssh hypnos 'launchctl print gui/$(id -u)/com.bbugyi.bob-vault-sync'
ssh hypnos 'launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.bbugyi.bob-vault-sync.plist'
ssh hypnos 'launchctl bootout gui/$(id -u)/com.bbugyi.bob-vault-sync'
ssh hypnos 'tail -n 80 /var/tmp/com.bbugyi.bob-vault-sync.err'
```

The LaunchAgent runs `bob vault-sync -q` every 60 seconds and at load.
launchd starts that command through `/bin/sh -c`, which `exec`s
`/Users/bbugyi/.cargo/bin/bob vault-sync -q`. Background Task Management then tracks
Apple-signed `/bin/sh` instead of the ad-hoc `bob` binary that `cargo install` replaces.
`launchctl print` shows `program = /bin/sh`.

Bob Mac Capture also runs `bob vault-sync -q` when the Refs panel opens (throttled to one pull per 5 s) and before a ⌘R refresh, so references pushed from athena or apollo show up without waiting for the LaunchAgent.

In Obsidian on the desktop, [Bob Ledger Tools](https://bobs-org.github.io/reference/plugins/agent-task-changes/#early-sync) runs `bob vault-sync -q` five seconds after the last edit of a task that has `#agent` or a working agent, so an agent's machine gets the edit without waiting for the LaunchAgent. It runs at most once every 10 seconds and ignores a sync that is busy or fails. A setting of the plugin turns it off.

## Agent task marker

A program that acts on tasks of agents can watch one file instead of reading the vault
over and over. A sync touches this empty file when it brings in a change to such a task:

```text
${XDG_STATE_HOME:-~/.local/state}/bob-cli/agent-tasks-changed
```

Only the file's time means anything. Bob does not know who watches it. Such a program
should still read the vault now and then, because a touch can be missed.

A sync compares each live note before and after what it brings in. A note counts when a
task that has `#agent` or an [agent link](agents.md#bind) on its own line was added,
removed or changed, on that line or anywhere under it. So a new or removed `#agent` counts
too. These do not count:

- A change to a task without an agent, or to text outside of tasks.
- The order of tasks in a note, blank lines, and the BLOCKS and LINKED FROM
  [rows](task-anatomy.md) that Bob writes from other tasks.
- Edits made on this machine, which the sync only commits.
- Notes under `done/`, hidden folders, and folders such as `_conflicts/`.

It covers every way commits reach the working copy: a fast-forward, a merge, a note that
could not be merged by block, a completed interrupted fast-forward, changes made from the
[note queue](#note-queue), and what a push retry fetches. This holds for the syncs that
other commands such as `bob nightly` run. A merge that is refused brings nothing in and
touches nothing.

The file has no switch, because a touch does nothing by itself. To stop a program from acting
on it, turn off that program's trigger. In sase-bob this is the `dispatch_lane` job.

Only machines listed in [`agents.machines`](agents.md#machine-hosts), by name or by a
hostname in `hosts`, touch the file. A
failure prints a warning that starts with `agent task marker:` and never fails the sync.
[`bob vault-sync status`](#status-checks) shows the path and the last time.

## Mac scheduled maintenance

The MacBook runs one cron job, `bob-tick`, every 5 minutes. Each run calls
[`bob tick`](tick.md), which runs every due step in one fixed order
(snooze → agents → gcal → gmail → gkeep → refs → projects → tasks → ideas → tidy), each
on its own cadence from `tick.steps` in `~/.config/bob/config.yml`: snooze and
agents every 5 minutes; gcal and gmail hourly; refs, projects, tasks, ideas, and tidy
every 15 minutes; gkeep manual. The job lives in the `cron:` data of `home/.chezmoidata.yaml`
in the chezmoi dotfiles repo, the only source of truth for every machine's
user crontab (see `cronctl`):

```yaml
- name: bob-tick
  machines: [hypnos]
  schedule: "*/5 * * * *"
  description: Run Bob's due background work in one ordered pass
  command: bob tick
```

Plain `bob tick`, not `-q`: a nothing-due tick is one line, so
`cronctl logs bob-tick` stays a readable history, and cron mails only on exit
1 or 2.

The old command name `bob task-status-hooks` keeps working as a permanent silent alias.

Because every step runs inside one tick, today's note comes first: snooze wakes
due later-today tasks and agents links the tasks agents picked up. Then intake
precedes derivation: gcal and gmail file, then refs, projects, and tasks tidy the
same rows later in the same pass. The hourly
gcal/gmail cadence keeps an awake Mac inside
[Bob Gmail](gmail.md#where-it-runs)'s two-hour `sync` staleness warning, and
`bob tick -d` shows what is due and why. Since one tick holds no vault lock
across steps — each child takes it itself — the `bob-vault-sync`
LaunchAgent and an open editor stay responsive; correctness comes from the
existing lock and guarded-write checks plus each step's retry behavior, not
from the schedule alone.

chezmoi installs this job as the marked `# BEGIN chezmoi-cron` block of the Mac's user
crontab and leaves every line outside the block alone. The line runs its command
through `~/bin/cronrun`, which sources `~/.profile` for `PATH`, skips a run while the
previous run of the same job still holds its lock, and appends the command's stdout and
stderr to `~/.local/state/cron/bob-tick.log` (rotated past 1 MiB). cronrun is silent on
success, so cron mails only failures: when a command exits non-zero, cronrun prints a
one-line summary and the last 40 lines of that run's log to stderr. Warnings and retry
progress from a run that succeeds stay in the log.

Inspect the Mac's job from any machine:

```bash
cronctl status hypnos                   # live state and the job's last run
cronctl diff hypnos                     # wanted block vs live block
cronctl logs bob-tick --machine hypnos  # tail the job's log
```

The Mac is often asleep, so `pending` means unreachable or not yet applied, not broken.

Change this schedule only through the `/crontab` skill flow (people run `cronctl edit`):
edit the `cron:` data, check it with `cronctl check` and `cronctl diff hypnos`, commit and
push, then converge with `chezmoi update -a` on the Mac or `cronctl apply hypnos` from any
machine. macOS refuses crontab installs over SSH (`Operation not permitted`) unless
Remote Login has Full Disk Access (System Settings > General > Sharing > Remote Login),
so without that grant `cronctl apply hypnos` reports `failed`, leaves the table unchanged,
and the Mac converges at its next local `chezmoi update -a`. Before a job relies on a
new `bob` flag, confirm that the Mac's binary lists it, for example with
`ssh hypnos '~/.cargo/bin/bob task reconcile --help'`. Never edit the crontab with
`crontab -e` or `ssh hypnos crontab -`: the next sync overwrites hand edits inside the
block. Each install first backs up the whole table under `~/.local/state/cron/backups/`,
and reverting the data commit rolls the jobs back.

## Nightly maintenance

athena's `bob-nightly` job, in the same chezmoi `cron:` data, runs `bob nightly` at
03:30 through cronrun; read its last run with
`cronctl logs bob-nightly --machine athena`. When
[daily tallies](stats.md#daily-tallies) are configured for the host, `bob nightly`
first runs their source commands, before it takes the lock. It then runs:

1. `bob vault-sync`
2. `daily tallies` (it writes the collected values into finished days' notes and
   makes one `stats: collect daily tallies (N notes)` commit only when a note
   changed; a failure here never stops the final sync)
3. `bob task archive`
4. `bob prose format --all --check` (report-only; pass unless bob fails)
5. period-note problem report (write nothing)
6. `bob areas sync` (the lock-free core: it repairs generated `## Areas`
   catalogs and makes one `areas: sync catalogs (N notes)` commit only when a
   catalog changed; a failure here never stops the final sync)
7. `bob projects sync` (the lock-free core: it syncs lifecycles and repairs
   generated `## Projects` catalogs and makes one
   `projects: sync lifecycles and catalogs (N notes)` commit only when a note
   changed; a failure here never stops the final sync)
8. `bob notebooks sync` (the lock-free core: it repairs generated `## Notebooks`
   catalogs and makes one `notebooks: sync catalogs (N notes)` commit only when a
   catalog changed; a failure here never stops the final sync)
9. `bob albums sync` (the lock-free core: it repairs generated `[!records]`
   indexes and owner `## Albums` catalogs and makes one
   `albums: sync (N notes)` commit only when an index or catalog changed; a
   failure here never stops the final sync)
10. `bob records tidy` (the lock-free core: it moves the flat details of filed
    answers beneath their `Answers` bullet, restamps valid date-colon notes in
    albums with `dated_notes: true`, removes empty record `## Notes`
    sections and redundant H1s, and makes one `records: tidy (N notes)` commit
    only when a note changed; a failure here never stops the final sync)
11. `bob vault-sync`

That ordering pulls the MacBook's latest notes before maintenance rewrites task blocks
and pushes the maintenance commit afterwards.

`bob task archive` also pushes its own commit. When another machine pushes the vault
while the archive runs, the night still passes: the archive lets a vault-sync cycle merge
and push ([Rejected push](task-archive.md#rejected-push)).

## Google Keep import history

`.bob/gkeep/imports/*.json` receipts are tracked shared history. They travel
with the imported tasks on every host that runs `bob vault-sync`, including
the MacBook. The vault allowlist ignores everything by default (`*`) and
un-ignores selected note and attachment extensions; JSON is otherwise allowed
only under `.obsidian`, so the vault root `.gitignore` also carries:

```gitignore
!/.bob/gkeep/imports/*.json
```

Any machine can finish or drop the record of an import that stopped halfway, so two can
do it at once. Vault-sync then merges the record itself: a finished one wins over a
dropped or an unfinished one, and two finished ones are equally good. It compares what
each side has at that path and ignores Git's rename detection, which takes a new record
for the old one under another name. Nothing is set aside, and no conflict is reported.

Do not move or delete those files, and do not disable commits, to make a Keep
import succeed. The one exception is a record that an
[import error names](gkeep.md#what-a-crash-leaves) and whose task is not in the vault. A bob-cli binary update cannot change vault ignore rules; the
allowance has to reach each host through this Git sync workflow. After the
change is on `origin/master`, `bob vault-sync` on the MacBook is the path that
makes `bob gkeep pull` able to track a new receipt.

## Reference sources

`.bob/ref-sources/<ref_type>/<stem>--<hash12>/` holds the write-once saved
Markdown (`source.md`) plus its render-time code catalog (`code.json`).
Audible book stores also keep the first trimmed catalog and chapter response
snapshot in `audible.json` with its fetch timestamp.
They travel with the vault on every host that runs `bob vault-sync`.
`source.md` is covered by `!*.md`, but JSON is otherwise allowed only
under `.obsidian`, so the vault root `.gitignore` also carries:

```gitignore
!/.bob/ref-sources/**/*.json
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/ref-sources/chat/probe--000000000000/code.json
```

A negated last match (`!/.bob/ref-sources/**/*.json`) means the file is
trackable. When `code.json` is ignored on a host, `bob ref create` still
files the reference and prints `warning: code catalogs are ignored...`.
See `docs/highlights-create.md#saved-markdown`.

## Prose snapshots

`.bob/prose-snapshots/<note-stem>/<version-id>/` keeps each prose note version's exact
Markdown in `original.md` plus its `snapshot.json` manifest. The manifest is the tracked
history; the text file must bypass Git's newline conversion so the stored SHA-256 remains
valid on every host. The vault root needs these rules:

```gitignore
!/.bob/prose-snapshots/**/*.json
```

```gitattributes
.bob/prose-snapshots/**/original.md -text
```

Check both rules on each host after they arrive through vault Git:

```bash
git -C ~/bob check-ignore -v .bob/prose-snapshots/post/probe/snapshot.json
git -C ~/bob check-attr text -- .bob/prose-snapshots/post/probe/original.md
```

The JSON manifest should be trackable. `original.md` should report `text: unset` because
the path has the `-text` attribute. `bob ref doctor` warns when either line is missing.
Staging directories end in `.tmp`, remain invisible to readers, and are reported by the
doctor until cleaned up.

[`bob prose snapshot`](prose.md#keeping-a-version) commits a version's two files itself
when the sync lock is free, and leaves them for the next cycle otherwise.

## Note snapshots

`.bob/snapshots/<route>.snap/<version-id>/` is the shared write-once store for note
snapshots. `<route>` mirrors the note's vault path without `.md`, so a note and a folder
with the same name never share a store. Each version keeps the exact bytes of every file
its print reads under `files/<vault path>`, plus a schema 2 `snapshot.json` manifest that
records each file's SHA-256, size, and role. Prose notes still keep their versions in the
[prose snapshot](#prose-snapshots) layout, and Bob reads both stores as one history. The
vault root needs these rules:

```gitignore
!/.bob/snapshots/**/*.json
```

```gitattributes
.bob/snapshots/**/*.md -text
```

Check both rules on each host after they arrive through vault Git:

```bash
git -C ~/bob check-ignore -v .bob/snapshots/post.snap/probe/snapshot.json
git -C ~/bob check-attr text -- .bob/snapshots/post.snap/probe/files/post.md
```

Once `.bob/snapshots/` exists, `bob ref doctor` warns when either line is missing. It also
names each damaged version and the reason: a kept file is missing or no longer matches its
SHA-256, the files no longer give the recorded version digest, or the manifest is missing,
unreadable, or disagrees with its folder. Bob never repairs a damaged version from live
notes. Staging directories end in `.tmp` and are reported until cleaned up.

`bob snapshots keep -w`, and `bob ref create` when it keeps a version before printing,
make one local commit per version they keep, `snapshots: keep <stem> vN`, holding only
that version's files and manifest. Each commits only when the vault is its own
repository's top level and vault sync isn't running. A missing rule keeps the version
locally, names the line, and commits nothing; the next vault sync commits it once the
rule is in place.

[`bob snapshots recover NOTE`](snapshots.md#recovering-old-reading-copies) previews
exact matches in this vault's Git history. Add `-w` to publish the matched versions
in one local commit. Naming the album covers its track and record prints too.
Missing digests and incomplete matches leave the reading copies marked `text not kept`.

After sync, run these checks on both hosts with a Bob that supports `snapshots`.

```bash
bob vault-sync status --json
bob snapshots check
bob snapshots list sase_blog_zettel -f json
bob snapshots show sase_blog_zettel VERSION -F sase_blog_zettel.md | shasum -a 256
```

Confirm that both hosts have synced the commit and that `check` finds no problems.
Replace `VERSION` with the same stable `id` from `list` on both hosts. Compare the
hashes of the verified bytes for the same path, repeating `-F` for other files as
needed. A single file's hash differs from the composite album digest. A new
arrival can move a `vN` number. A queued PDF stays in that host's `xlib/` until
intake files it, even when the kept version has already synced.

## Stats review journal

`.bob/stats/review/*.jsonl` is the per-host review-walk journal. Each
host appends to its own monthly file; readers union the files and never
rewrite them. The files contain no task text and no derived metric
values. They travel with the vault on every host that runs
`bob vault-sync`, including the MacBook. JSON is otherwise allowed only
under `.obsidian`, so the vault root `.gitignore` also carries:

```gitignore
!/.bob/stats/**/*.jsonl
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/stats/review/2026-10.probe.jsonl
```

A negated last match (`!/.bob/stats/**/*.jsonl`) means the file is
trackable. The directory is created on the first counted `]s` answer;
its absence is expected until then. Do not move or delete host files to
make a metric look complete. The journal contract lives in
[stats.md](stats.md#review-journal).

## task type journal

`.bob/themes/<host>.jsonl` is the per-host task type preference
journal (hide, unhide, color pin, and rename). Each host appends
to its own file; readers union every `*.jsonl` in the directory and
never rewrite them. Bob is the only writer. JSON is otherwise allowed
only under `.obsidian`, so the vault root `.gitignore` also carries:

```gitignore
!/.bob/themes/*.jsonl
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/themes/apollo.jsonl
```

A negated last match (`!/.bob/themes/*.jsonl`) means the file is
trackable. The directory is created on the first hide, unhide, color, or
rename write; its absence is expected until then. A host that has not synced
this allowlist keeps its hides local until it does. The journal contract
lives in [task-types.md](task-types.md#pt4-preferences-journal).

`bob types migrate` commits once (`bob types migrate: N fields, M defaults`)
and post-syncs; undo is `git revert` per the
[migrate runbook](task-types.md#migrating-theme-spellings).

`bob types rename` commits once (`bob types rename: OLD → NEW`) and
post-syncs; undo is `git revert` per the
[task type rename runbook](task-types.md#pt10-global-rename).

`bob types split` commits once (`bob types split: OLD → T1, T2, …`) and
post-syncs; it writes no journal event. Undo is `git revert` per the
[task type split runbook](task-types.md#pt11-split-by-entry).

`bob relations rename` also commits once (`bob relations rename: OLD → NEW`)
and post-syncs. Its verified rewrite changes relation-label spans only,
including `done/` and the previous daily note. Undo the whole operation,
including its journal event, with `git revert <rename-commit>`.

The vault root `.gitattributes` unions concurrent theme-journal appends:

```gitattributes
.bob/themes/*.jsonl merge=union
```

Check the attribute with:

```bash
git -C ~/bob check-attr merge -- .bob/themes/apollo.jsonl
```

The expected output ends with `merge: union`.

## Relation label journal

`.bob/relations/<host>.jsonl` is the per-host relation label
preference journal (describe, hide, unhide, and rename). It follows the theme
journal's rule: each host appends to its own file, readers union
every `*.jsonl` in the directory, and bob is the only writer. The
vault root `.gitignore` also carries:

```gitignore
!/.bob/relations/*.jsonl
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/relations/apollo.jsonl
```

A negated last match (`!/.bob/relations/*.jsonl`) means the file is
trackable. The directory is created on the first describe, hide,
unhide, or rename write. The vault root `.gitattributes` unions concurrent
relation-journal appends:

```gitattributes
.bob/relations/*.jsonl merge=union
```

```bash
git -C ~/bob check-attr merge -- .bob/relations/apollo.jsonl
```

The journal contract lives in
[task-relations.md](task-relations.md#16-label-vocabulary).

## Attachment origin journal

`vid/` clips sync through the same extension allowlist as images:
`!*.mp4 !*.mov !*.webm !*.mkv` keep every copied clip on every host.
Attachment capture and import follow vault-sync's 50 MiB warning and
95 MiB refusal thresholds, and refuse destinations the vault
`.gitignore` would keep local. See the shared
[attachment safeguards](attachments.md#copy-safeguards).

`.bob/attachments/<host>.jsonl` is the per-host attachment origin
journal: where each image, video, or file `%c` or `bob attachments import`
copied into the vault came from. It follows the theme journal's rule:
each host appends to its own file, readers union every `*.jsonl` in
the directory, and bob is the only writer. The vault root `.gitignore`
also carries:

```gitignore
!/.bob/attachments/*.jsonl
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/attachments/apollo.jsonl
```

A negated last match (`!/.bob/attachments/*.jsonl`) means the file is
trackable. The directory is created on the first copy or import write.
The vault root `.gitattributes` unions concurrent origin-journal
appends:

```gitattributes
.bob/attachments/*.jsonl merge=union
```

```bash
git -C ~/bob check-attr merge -- .bob/attachments/apollo.jsonl
```

The journal contract lives in [attachments.md](attachments.md).

## Google Calendar journal

`.bob/gcal/<host>.jsonl` is the per-host `bob gcal sync` journal: which
Events rows and MEET links Bob wrote, which rows you removed, and which
series roots it learned. It never carries titles, descriptions, attendees,
or tokens. Each host appends to its own file, readers union every `*.jsonl`
in the directory, and bob is the only writer. The vault root `.gitignore`
also carries:

```gitignore
!/.bob/gcal/*.jsonl
```

The vault root `.gitattributes` unions concurrent journal appends:

```gitattributes
.bob/gcal/*.jsonl merge=union
```

```bash
git -C ~/bob check-ignore -v .bob/gcal/apollo.jsonl
git -C ~/bob check-attr merge -- .bob/gcal/apollo.jsonl
```

`bob gcal doctor` checks both rules. The journal contract lives in
[gcal.md](gcal.md#sync).

## Bank import journal

`.bob/bank/<host>.jsonl` is the per-host `bob bank import` journal: which
posted exports were consumed and which row identities were written,
matched, or recorded before an account's start. It never carries FITIDs,
account or routing numbers, or raw export bytes. Each host appends to its
own file, readers union every `*.jsonl` in the directory and never
rewrite them, and bob is the only writer. The vault root `.gitignore`
also carries:

```gitignore
!/.bob/bank/*.jsonl
```

Verify the path is not ignored:

```bash
git -C ~/bob check-ignore -v .bob/bank/apollo.jsonl
```

A negated last match (`!/.bob/bank/*.jsonl`) means the file is
trackable. The directory is created on the first import; its absence is
expected until then. Before installing month rows, `bob bank import`
checks this journal destination and refuses if Git still ignores it; it
does not force-add ignored data. The vault root `.gitattributes` unions
concurrent journal appends:

```gitattributes
.bob/bank/*.jsonl merge=union
```

```bash
git -C ~/bob check-attr merge -- .bob/bank/apollo.jsonl
```

The journal contract lives in [bank.md](bank.md#import).

Each import commits once — `bank: import N rows (<alias>)`, with a
stable comma-separated alias list for multi-account batches — and
carries both the month-note rows and the journal append in that one
scoped commit. `N` counts new waiting rows, never matches or journal
events. Identical replay commits nothing. Undo a bad import with `git
revert` of the import commit, then `bob vault-sync`.

## Authored content coverage

The vault allowlist ignores everything by default (`*`) and re-includes only
selected extensions. That allowlist used to miss authored content outside notes
and standard attachments: mind maps (`*.xmind`), zorg templates (`*.zot`),
diagrams (`*.puml`), text files (`*.txt`), textbundle bodies (`*.markdown`),
the textbundle manifest, one extensionless installer note, and the legacy
migration reports and helper sources. Those paths had no off-host copy once
Obsidian Sync was retired. The vault root `.gitignore` now carries narrow
re-includes for them:

```gitignore
!*.zot
!*.xmind
!*.puml
!*.tsv
!*.markdown
!*.txt
!/_meta/migration/inventory.json
!/_meta/migration/reports/*.tsv
!/_meta/migration/*.txt
!/_meta/migration/tools/*.py
!/lib/docs/sase_INSTALL
!/lib/docs/*.textbundle/*.json
!/lib/docs/*.textbundle/*.markdown
```

`*.py` and `*.json` stay narrowly scoped to those migration and textbundle
paths so caches, plugin builds, and machine-local state stay ignored. The
migration reports and helper sources were checked for secrets and regenerable
junk before inclusion; `__pycache__` output stays excluded.

Intentional exclusions that remain ignored: `lit_review/` and `xlib/` (out of
band by design), custom `bob-*` plugin builds including
`block-id-prompt` (redeploy from the `bob-plugins` source repo),
caches and bytecode, editor and OS state, `sdd/` machine-local state, and the
two over-100-MiB `old_lib` PDFs (GitHub rejects them; they stay in the athena
`old_lib` backup copy). `.bob/gkeep/migrate-tasks/*.json` receipts also stay
ignored. They are the crash-recovery and commit-retry journal of
`bob gkeep migrate-tasks` on the host that ran it ([gkeep.md](gkeep.md)), so
they are machine-local state. The migrated notes commit normally, and the
shared Keep import history in `.bob/gkeep/imports/` stays tracked.

Verify coverage with exit codes (`1` means trackable, `0` means ignored):

```bash
git -C ~/bob check-ignore -q xmind/zorg.xmind || echo "trackable"
git -C ~/bob check-ignore -q lit_review/acx_dev_syntax_1.pdf && echo "ignored"
```

Text files commit through the vault's `* text=auto eol=lf` normalization, so a
restored working-tree copy can differ from the pre-backup bytes by line
endings alone (the migration TSVs carry CRLF). Blob-level comparison is the
check that matters: every covered file's `git hash-object` matches its
`origin/master` blob.

The vault root `.gitattributes` also unions concurrent journal appends:

```gitattributes
.bob/stats/**/*.jsonl merge=union
.bob/themes/*.jsonl merge=union
.bob/relations/*.jsonl merge=union
.bob/attachments/*.jsonl merge=union
.bob/gcal/*.jsonl merge=union
.bob/bank/*.jsonl merge=union
```

Check the attribute with:

```bash
git -C ~/bob check-attr merge -- .bob/stats/review/2026-10.probe.jsonl
```

The expected output ends with `merge: union`.

## Highlights intake

`lit_review/` and `xlib/` are gitignored. `lit_review/` is out-of-band storage: copy it
explicitly when a second machine needs the PDFs.

`xlib/` is a gitignored, host-local intake queue. Never rsync it between hosts: a
cross-host copy can race the local drain and create two reference notes for one capture.

By default, `bob ref create`, the ref-jobs worker, and `bob gkeep pull` file the PDF,
reference note, and reading task together under `bob_sync.lock` then `scan.lock`, and
commit those paths as one change. If intake is kept or cannot safely run, the PDF stays
in that host's `xlib/`; no other host is needed to finish it.

On athena and apollo, chezmoi installs and enables `bob-ref-intake.timer`. It runs
`bob ref scan --intake-only` two minutes after boot and every two minutes after that.
The timer drains only that host's queue; an empty queue takes no lock and performs no
sync. Recover or drain a queue manually with:

```bash
ssh athena 'bob ref scan -i'
ssh apollo 'bob ref scan -i'
```

The MacBook's `bob-tick` cron job runs the full annotation scan as its `refs`
step (at most every 15 minutes, and only when `lib/` or `xlib/` changed or the
6-hour full-scan ceiling hits). It also drains files in the Mac's own `xlib/`;
it never pulls the Linux queues, so Mac-local queued creates are not missed. See
[Mac scheduled maintenance](#mac-scheduled-maintenance) for its exact schedule.

The old `bob_xlib_pull` bridge and its `pre_scan_hook` configuration are retired. Each
host now has exactly one intake drainer: the local timer on athena/apollo and the local
full scan on the Mac. Keep any custom pre-scan hook independent of intake; the
hook runs with neither scan-owned lock held, so a hook that runs
`bob vault-sync` lets vault-sync complete before planning.

Useful checks:

```bash
bob ref doctor
ssh hypnos 'PATH="$HOME/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin" bob ref doctor'
```

## Custom plugins

The custom `bob-*` Obsidian plugins stay gitignored in the vault. The MacBook's source
checkout lives at `~/projects/github/bobs-org/bob-plugins`; refresh the vault copy
manually when needed:

```bash
ssh hypnos 'bob plugins list'
ssh hypnos 'bob plugins sync'
```

## Status checks

`bob vault-sync status` prints the last run in a human format. Use JSON for automation:

```bash
bob vault-sync status --json
ssh hypnos 'bob vault-sync status --json'
```

The record includes attempt and success timestamps, local and remote SHAs, files
committed, push retries, duration, conflict-copy paths (`conflicts`), the `auto_merged`
notes that were merged by block with nothing set aside, interrupted-merge recovery,
`aborted_merge_head`, `halted_merge_head`, `interrupted_fast_forward_recovered`, this
cycle's `clobbers` and the persistent `recent_clobbers` (last 10), and the last error.
A `clobbers` row is either `quarantined` (with a `matched_note`, evidence, and
conflict copy) or `restored_emptied` (an emptied note restored from `HEAD`, with no
conflict copy). The halted SHA and clobber rows are shown in red in the human status
panel. `clobbers` resets each cycle; `recent_clobbers` keeps the latest detections so
the next cycle, a minute or less later, does not hide them.

Both formats also list the open [conflicts](conflicts.md) as `open_conflicts`. It is read
from the journals when you ask, so it covers every machine and not only the last cycle.
In JSON it is null when a journal cannot be read.

The [note queue](#note-queue) is read in the same way. In JSON `note_queue` is null when it
cannot be read, and otherwise has:

| Field | Meaning |
| --- | --- |
| `enrollment` | `none`, `publishing` (this machine, not on the remote yet), `active`, or `competing` |
| `machines` | The enrolled machine, or all that compete: `host`, `installation`, `enrolled_at`, `operations`, and `is_this_machine` |
| `pending`, `held` | How many changes are not in their note yet, and how many of those need an answer |
| `oldest_at`, `last_delivered_at` | Times or null |
| `last_error` | On the enrolled machine, why a change could not be made (`message`) and `since` when, or null |
| `changes` | Each pending change: `id`, `host`, `at`, `path`, `block`, `operation`, `version`, and `stage` (`queued`, `waiting`, `held`, or `unsupported`) |
| `warnings` | [What is wrong](#when-nothing-moves), with what to do about it |

Both formats also show the [agent task marker](#agent-task-marker). In JSON
`agent_task_marker` has:

| Field | Meaning |
| --- | --- |
| `path` | The file a sync touches |
| `touched_at` | When a sync last touched it, or null if none has |
| `enabled` | Whether `agents.machines` lists this machine; null when the `agents` configuration cannot be read |

## Rollback

Rollback to git, not Obsidian Sync. Tag the pre-cutover commit before risky changes and
use the filesystem backups from the migration if the vault must be restored. Obsidian
Sync was over quota when this channel replaced it, so it is not a reliable rollback
target. To undo a `bob ref migrate-tasks --write` or `bob ref migrate-zorg --write` commit, follow the rollback runbook in
`docs/ref.md` (`git revert` of the migration commit, then `bob vault-sync`).

Before you put an older Bob on any machine, [turn the note queue off](#turning-it-on) and
follow [Going back to an older Bob](#going-back-to-an-older-bob). An older Bob would leave
queued changes where they are. Open conflicts stay in the journal, and `bob conflicts` lists
them again once Bob is current.

Keep the disabled `ob-sync-bob.service` and `ob-sync-bob-poll` files through the soak.
Unlinking Obsidian Sync, logging out of the Sync account, removing the old service
files, and canceling the subscription are user-timed cleanup steps after a clean soak.
