# Move open tasks between notes

`bob task move` moves selected open `#task` blocks into an area or eligible
project note. It keeps task content and review metadata intact while repairing
references and dependency identities across the Markdown vault. Capture inbox
routing reuses this engine inside the capture batch: an `--inbox-route`
answer moves the candidate exactly as a move would (see
[capture.md](capture.md#routing-inbox-tasks-out)).

In Obsidian, `Ctrl+Shift+M` moves the task under the cursor when you pick an area or
project under **Stays a task**. The plugin writes that move itself, without running
`bob`. The other rows turn the task into a note or merge it into another task, which is
[`bob task merge`](task-merge.md). See [Move or file a task from
Obsidian](guides/move-or-file-a-task.md).

Moving a task without an explicit `[type::]` field to a note whose chain
yields a different inherited type relocates its live Task Link via the
shared relocation rule (D8): a backlog task never gains a link, an already
agreeing link stays, a running sole-link entry renames in place, a running
shared entry gains ` + TYPE`, otherwise the link moves to the entry
`place(TYPE)` would choose, renames a sole-link placeholder, or creates a
`— TYPE` placeholder directly below the source. A task with an explicit
field keeps its type, so no relocation happens. Frontmatter `parent:`,
`task_type:`, and config edits are not gestures; the `type_mismatch` lint
covers them. Type creations are never refused: the relocation always
applies and the whole edit is written.

A [question](questions.md#what-counts-as-a-question-task) keeps its type. When only
the source note's chain makes a task a question, and the destination's would not,
the move writes that type on the task line (`[type:: QUESTION]`). Its subtasks get
the same treatment, and no other line changes. The task then has an explicit type,
so its Task Link stays where it is. Without a `questions:` block no move writes a
type.

## Command

```text
bob task move [OPTIONS] <SOURCE> <DEST> (-b ID | -m TEXT)...
  -b, --block ID               Select by trailing block id without ^; repeatable
  -d, --dry-run                Plan and print only
  -f, --format human|json      Default: human
  -h, --help                   Show help
  -m, --match TEXT             Select by literal task-line substring; repeatable
  -o, --offline                Skip both sync cycles; commit locally
  -r, --retry-timeout SECONDS  Lock wait and re-plan budget; default 60, 0 fails fast
```

`SOURCE` and `DEST` accept a note stem or vault-relative path, with or without
`.md`. Paths must resolve uniquely inside `BOB_DIR`. A bare stem that matches
more than one note is ambiguous and lists every candidate; an explicit root
filename (`source.md`) or directory path (`folder/source`) selects one of them.
A missing explicit path such as `missing/source` fails; it does not fall back
to another note with the same basename.

Selectors can be combined (`-b` and `-m` together). Each one must identify
exactly one top-level open task line with checkbox `[ ]`, `[*]`, `[/]`, or
`[?]`. `--match` is literal and case-sensitive. Repeated and overlapping
selectors are deduplicated, and selected blocks move in source order. A match
can select a task without an Obsidian block id; the command does not create
one.

```bash
bob task move --dry-run -f json inbox projects/launch -b draft -m 'Check readiness'
bob task move inbox projects/launch -b draft -o
```

## Many tasks into one note (`-t`)

`bob task move -t <NOTE> <TASK>...` moves many tasks into one note in typed
order, on the shared command shell. Each positional is a task locator
(`note:block-id`, split on the last `:`; `[[note#^id]]` is also accepted).
The run plans one `plan_task_move` per locator against staged snapshots, in
typed order, with freshness stamped and Task Links relocated exactly as a
`Ctrl+Shift+M` move does. A source already in the destination note is refused
(`move_same_note`).

```bash
bob task move -t db inbox:bench work:pgdump
```

This command commits as `bob task move -> db (2 tasks)`. The report starts
with `↪ Moved 2 tasks into db.md › Tasks`. Specifying a target task with
`-t db:upgrade` gives `move_to_task` and suggests `bob task merge -i db:upgrade …`.

In capture, `@inbox+bench > @db` moves `bench` if `db` is an area or open
project. `@inbox+bench > @db+upgrade` [merges](task-merge.md) it into
`upgrade`. Drawers, sections, records and notebooks also use task merge.

## Refusals and placement

The command validates every selector and destination before writing. It refuses
missing or ambiguous notes, absolute or escaping paths, unsupported filesystem
objects, identical source and destination, and a destination under `done/`
(a source under `done/` moves only through
[bob task restore](task-archive.md#restore)). It
also refuses closed, nested, non-task, and `^prj` selections; an ambiguous block
identity; a non-canonical existing `[id::]`, including a stale extra field on
the same task; an encoded identity that collides with another live note
(`a/b.md#^x` and `a__b.md#^x` both encode `a__b__x`); an unrepresentable
required identity such as a path that cannot be encoded; and a selected task
whose managed Depends-On child targets the destination's `^prj`. Code fences,
frontmatter, and inline code are not live identities.

An [idea note](idea-notes.md) is never a destination, and the refusal names its
owner. Moving a task out of one works. Only
[`bob ideas sync`](idea-notes.md#bob-ideas-sync) puts tasks in.

The destination must be an area, or a project with frontmatter status `wip` or
`waiting` whose `^prj` is still open. A closed `^prj` (Done or Canceled) is
refused with a hint to reopen the project first, matching the
[capture-targets](reference/cli/capture-targets.md) terminal exclusion.
A project whose frontmatter status is already Done or Canceled gets the same
hint. A project needs an existing `## Tasks` section. An area without one
gets `## Tasks` appended. Moved tasks are inserted at the end of the unfenced
`## Tasks` intake, after existing tasks, trailing prose, and the badge strip,
and before the first real `###` status-group heading or the next `##` section.
Fenced example tasks and headings do not count as intake. Deeper-indented
children, nested tasks, managed child blocks, the task's
[answer](task-anatomy.md#answer), and child anchors travel with the selected task.

A task's direct `sase` fence travels with that task, including when the moved task
contains nested task owners. Bob copies the fence bytes as authored; list-like examples,
block IDs, and links inside the fence do not affect move selection, ID collision handling,
or link repair. If a fragment must change outer list depth, Bob rebases only that
container indentation and keeps payload indentation and line endings intact.

When the destination `^prj` is Blocked (`[?]` or `#prj_is_blocked`), only `[?]`
tasks can move there. For Ready, Next, and Pending tasks, move with Ctrl+Shift+M
when the move also needs its interactive promotion and today's Task Link pruning.
The command does not reconcile status or project blocking automatically; run
`bob task reconcile` when the report says reconciliation is pending.

Capture project-note move bullets reuse the task-move engine with two
capture-only rules. `- ^id` and `- :id` place the existing task block at the
bullet's draft-order slot in the destination `## Tasks` section; normal
`bob task move` and inbox routing keep their intake placement. Capture refuses
an incoming task or descendant ID collision instead of applying the command's
suffix-renaming rule. The shared movable-root eligibility check exposes open,
top-level `#task` rows (including rows without IDs) and excludes closed,
nested, ambiguous, and `^prj` tasks. A blocked-at-birth project accepts only
Blocked tasks. Answers to `- ^^` expand server-side into those same move
bullets at the `^^` slot in parent order, and ID-less picks gain their minted
ID in the same guarded batch.

## Identity and reference repair

Existing task status, title, priority, schedule, `[fresh::]`, `[keeps::]`,
`[unblocked::]`, tags, and authored children are preserved. The command does
not stamp freshness, change lanes, promote prerequisites, consume ledger links,
or run reconcile. A task without `[id::]` remains without it.

If an incoming block id collides with an anchor already in the destination, the
moved block gets the next available suffix. In an
[idea-note pair](idea-notes.md#block-ids), an id in either note collides. Ids that differ only in case collide,
because Obsidian opens `[[note#^QA]]` and `[[note#^qa]]` as one link. The report
lists every rename.
Capture move bullets use refuse-on-collision so the authored destination IDs
remain stable and the task is never silently renamed.
Existing canonical `[id::]` fields and exact matching `[dependsOn::]` tokens
are updated to the destination path and final block id. Links to moved blocks
are repaired across Markdown notes, including `done/`, daily notes, and `ref/`:
wikilinks, embeds, aliases, Markdown block links, and applicable pathless links.
Pathless links are resolved using the original note context so co-moved targets
and destination links retain their intended meanings.

Reading tasks drag their reference along: when a moved block is a v2 reading
task (its root line carries the exact `#ref` token, a trailing `^ref-…` block
id, and a first wikilink resolving to a `ref/` note), the move also rewrites
that reference note's frontmatter `parent:` to the destination residence and
heals the managed embed slot, in the same write batch and the same commit.
The rule never stamps freshness and never refuses the move: when the embed
names another block, several open tasks claim the ref, or the destination is
not a root residence, the plan keeps the move, leaves `parent:` for the next
scan to repair, and reports a warning. Capture transfers and inbox routing
inherit the rule through the shared engine.

Bound tasks drag their [agent notes](agents.md#bind) along the same way: for
each agent link on a moved task's line, and each entry of its
[Agent Log](task-anatomy.md#agent-log), the move rewrites that agent note's
frontmatter `parent:` and `task:` to the destination in the same write batch.
The note of a log entry follows only if the run was [logged](agents.md#logged) for
this task, so an entry that somebody typed takes nothing along.
A missing or damaged agent note is a warning, never a refusal.

## Moving a reference

For an intentional reading-parent change, use `bob ref reparent <REF>
<PARENT>` (or batch form `bob ref reparent -P <PARENT> <REF>...`). It moves
the selected live reading task, or transplants a closed archived reading task
into the destination parent's `done/` archive, and repairs the reference's
`parent:` and managed embed in the same guarded write, then applies the
canonical freshness stamp to moved open roots. `-F` also moves eligible open
annotation follow-ups in the same live source note. Use `--dry-run` first to
review the exact reference and task paths. See
[Moving a reference](ref.md#moving-a-reference) for frontmatter-owned
references, refusal cases, report fields, and online versus offline behavior.

## Preview, writes, and Git

`--dry-run` uses the live planner without acquiring the lock, syncing, probing
Git, creating recovery state, writing notes, or committing. Its output marks
the result as a plan. A live invocation acquires the shared `bob_sync.lock`
maintenance lock with bounded waiting, pre-syncs a Git vault, then scans and
plans the synchronized snapshot. Guarded writes validate the complete Markdown
read-set and membership, stage each replacement, wait through the structural
quiet period, and retry a fresh scan and plan after concurrent-change,
quiet-period, or unstable-read failures while budget remains.

The destination is written first, repaired link-only notes next, and the source
last. Capture batches extend this to a stable topological order: every move
destination is replaced before its source, including chained project-note
moves and inbox routing through the shared capture helper. Other touched files
retain first-touch order. Replacements are atomic per file; a multi-file move is not one atomic
transaction. If a write stops partway through, the command does not replay the
selectors. It reports exactly which paths were applied and deferred, preserves
the writer's recovery directory, and requires inspection before another move
attempt.

After a successful write, a Git vault commits exactly the changed paths in one
`bob task move …` commit and runs a post-sync cycle. Pre-sync changes are
committed separately by vault-sync. `--offline` keeps the lock and scoped local
commit but skips both sync cycles. A non-Git vault is written safely with a
warning and no commit or sync. Commit or post-sync errors leave the local write
in place and are reported. If a write already stopped partway through, a later
commit or sync failure is added as a warning on that same report; the primary
partial-apply error stays in `error`, the exit status stays nonzero, and the
command does not imply the move completed.

## Output

Human output lists each task, source line and destination, block-id renames,
per-file link and dependency-token counts, the commit SHA when present, and the
reconcile hint when needed. Set `NO_COLOR` to disable color.

`-f json` writes exactly one JSON object to stdout; progress and warnings go to
stderr. Schema version 1 contains:

- `ok`, `dry_run`, `moves[]`, `renamed_block_ids[]`, `repaired_files[]`,
  `ref_parents[]` (omitted when empty), `needs_reconcile`, `warnings[]`, and
  `relocated[]` (omitted when empty).
- `git.mode` (`sync`, `offline`, `not_a_worktree`, or `dry_run`) and nullable
  `git.pre_sync`, `git.commit`, and `git.post_sync` stage records. Stages not
  run are `null`.
- `applied_paths[]`, `deferred_paths[]`, and `recovery_directory` for write
  outcomes.
- `error` as `null` on success or `{stage, message, hint}` on failure. Usage
  errors are handled by clap and exit 2; operational errors exit 1.

`moves[]` records source and destination paths, source line, `destination_line`
(the 1-based landing line), `destination_section` (the H2 the landing line sits
under, or null), `status_symbol`/`status_name` (the moved task's final status),
title, nullable old and new block ids, and nullable old and new dependency ids. Rename records
include destination path and old/new block ids. Repaired-file records include
`path`, `link_count`, and `dependency_token_count`. `ref_parents[]` records
each followed reference as `{note, from, to, block_id, embed_updated, title}`
where `from` is the previous parent route (null when the key was missing) and
`to` the new residence route; human output prints one
`📖 <Title> now lives under <route>` line per reference. `relocated[]` records
each moved link as `{route, block_id, from, to, type}` where `from` is the
source entry name (null when unnamed), `to` the destination entry name, and
`type` the new inherited type name; human output appends
`· link moved to TYPE` to each relocated move. The Git commit record
contains `sha`, `subject`, and the exact `paths`; pre-sync contains `ok`,
`files_committed`, and `error`; post-sync contains `ok`, `pushed`, `conflicts`,
and `error`.
