# Task requirements

A task can carry **requirements** ("reqs" in compact UI): checkbox children
without `#task`, nested as deep as the work needs, drawn as one quiet
diamond in the owner's ink. They are met when the task closes and can never
be ticked early. They can be dropped with a reason or carried into their own
task, and the close card audits them once.

This file is the contract every implementation cites. The Rust side is
`src/native/task_reqs.rs` (pure recognizer), surfaced through the task block
layout, capture grammar, carry, and the successor card in later phases. The
JavaScript twins port the recognizer, layout, and writers against the copied
vectors. If an implementation disagrees with a vector, fix this doc first in
the same change.

> Met when this task closes. Drop it or make it a task if the scope changes.

## 1. What a requirement is

A **requirement** ("req") is a Markdown list item that meets all of these:

1. Its body starts with a checkbox (`[c] `).
2. It does not carry the global filter token (`#task`), matched as a whole
   token the way `note_tasks` matches it (`#tasks` and `#taskbar` are not
   the filter).
3. Its **structural parent**, the nearest shallower list item, is a real
   `#task` line or another req.
4. It is outside code fences (including fences nested in list items) and
   outside quote lines.

A fenced example stays in its parent's source range. Its bullets and
checkboxes never become notes, requirements, or parents of later rows. For
a list-item fence, align the closing marker with the opening backticks or
tildes. A bullet followed by backticks inside the example is literal text.
An unclosed child fence ends before the next task at the owner's indentation.

Following structural parents up the chain reaches exactly one real task, the
req's **owner**. Depth is 1 for a direct child of the owner, and each req
ancestor adds 1. Depth is computed, never stored, so re-indenting a branch
keeps it right.

```text
- [ ] #task Ship the exporter ^export          ← owner
	- ⛓️ **DEPENDS ON:** [[#^parser]]          ← links
	- [ ] Handles supported inputs              ← req, depth 1
		- [ ] Handles Windows files             ← req, depth 2
			- [ ] Preserves CRLF                ← req, depth 3
			- Fixture: windows.csv              ← note of "Handles Windows files"
		- [ ] Handles empty input               ← req, depth 2
	- [-] Benchmarks within 5% of v1            ← dropped req
		- ❌ **CANCEL LOG**
			- *2026-11-21 14:32* — v1 is gone
	- [>] [[#^export-docs|Docs cover every flag]]  ← carried req
	- **Notes**                                 ← drawer (NOTES first)
		- Morgan reported the original issue.
	- 🛠️ **WORK LOG**                           ← logs (an Agent Log is last)
```

These are **never** reqs:

- a checkbox under a note, a drawer, a managed link line, a Gmail wire, one of
  Bob's warnings, or a log;
- a checkbox in a notebook, a Pomodoro row, a bank row, a fence, or a quote;
- any line that carries `#task`. A nested `#task` child is a **subtask**,
  which is the existing contract term (`subtasks`, `open_subtask`). It starts
  its own ownership boundary and owns its own reqs.

A plain note, drawer, or log between a checkbox and the task breaks the
chain. A pasted checklist under `NOTES` or another drawer, or under a req's note, therefore
stays an ordinary checklist. "Any checkbox somewhere below a task" is
explicitly **not** the rule.

A req **never has**:

- `#task`, `[created::]`, a lane, freshness, priority, a schedule, or
  dependencies;
- Task Links, walk rows, Ready-cap or Today membership, or stats.

A req **may have**:

- child notes, child reqs, a trailing `^anchor`, and a ❌ CANCEL LOG child
  when dropped;
- one trailing `[created_at:: YYYY-MM-DDTHH:MM]` birth minute, directly
  before any trailing `^anchor`, when Bob witnessed it being added after its
  task's creation session. Reqs born with their task stay plain. The
  [birth-minute contract](task-instants.md#requirements) owns its validity
  and write gate; it is never a `created` date and never a close minute.

Drawer recognition and title rules are defined in the
[task drawer contract](task-drawers.md).

The moment a req needs any of the "never has" items, it is carried into a
real task. A `^prj` task may own reqs; they are the project's completion
criteria.

**Safety bound.** Depth above `MAX_REQ_DEPTH` (16) is reported as `req_depth`,
and writers refuse it. Nothing is flattened or dropped silently.

## 2. State model: met is derived, never written

| Bytes on the req                       | Owner open                        | Owner done (`[x]`) | Owner cancelled (`[-]`) |
| -------------------------------------- | --------------------------------- | ------------------ | ----------------------- |
| `[ ]`                                  | **Pending**                       | **Met** (derived)  | **Moot** (derived)      |
| `[-]`, plus an optional ❌ CANCEL LOG  | **Dropped**                       | Dropped            | Dropped                 |
| `[>] [[#^id\|Alias]]`                  | **Carried**                       | Carried            | Carried                 |
| `[x]` / `[X]` (hand-written or legacy) | Met                               | Met                | Met                     |
| any other mark                         | Pending, flagged, never rewritten | Met                | Moot                    |

**Ancestor rule.** A req whose ancestor req is Dropped or Carried is
**Excluded**, and the effective state records which ancestor excluded it.
Its bytes stay unchanged. Excluded reqs are never called met. They return to
Pending when that ancestor is restored. A descendant that was dropped or
carried on its own keeps that state.

A hand-ticked `[x]` on an intermediate req is Met for itself only. Its
pending descendants stay Pending while the owner is open.

**What follows from this:**

- **No Bob writer ever writes req completion.** Bob can drop a req
  (`[ ]` → `[-]` plus a Cancel Log), restore it (`[-]` → `[ ]`), carry it
  into a task (leaving a `[>]` stub), or [demote that task](task-demote.md)
  back into the req (`[>]` → `[ ]`).
- **Reopening is free.** Reopening the owner makes its `[ ]` reqs pending
  again without any write.
- **Every close path is correct by construction**: capture, Ctrl+Enter,
  Alt+], gcal past-day sync, collect-done, mobile, raw edits.
- **The accepted cost.** Raw or GitHub views of `done/` show `[ ]` boxes
  under done tasks.

## 3. Task block layout and the NOTES drawer

One shared module, `task_block_layout` (`src/native/task_block_layout.rs`),
answers one question: "where does a new child of kind K go?". It has a
JavaScript twin backed by the RL vectors, and its requirement writers (below)
are backed by the RW vectors.

The zones, in order:

1. **Cancel Log.** It stays first wherever a Cancel Log exists. This is the
   existing contract.
2. **Answer.** The one [answer bullet](task-anatomy.md#answer), if any, with
   its details. It is never a loose note.
3. **Managed links.** DEPENDS ON, BLOCKS, SUB-PROJECTS, LINKS, LINKED FROM.
4. **SASE block.** The single direct `sase` recipe fence, if any. The child
   owns its exact fence extent (bounded end), not the generic
   through-next-sibling extent, so guards and writers copy byte-preserving
   ranges. It never counts as authored prose, a note home, or scoopable
   content.
5. **Reqs.** Each req moves with its whole subtree.
6. **Authored.** Loose notes and nested `#task` subtasks, in authored order.
   A direct Gmail wire and each of [Bob's warnings](task-anatomy.md#warnings) is
   managed and pinned in its existing direct-child slot.
7. **Drawers.** `NOTES` comes first on every task (writers create
   `- **Notes**`; an existing bold Notes header is reused as-is), then the
   other drawers in authored order.
8. **Logs.** SCHEDULE, WORK, ROTTEN, REOPEN, in their existing relative
   order.

**Zone rules:**

- Writers insert into the right zone.
- Order _within_ a zone is authored order and is never re-sorted.
- A direct Gmail wire is one link-only child bullet whose wikilink target sits
  under `gmail.folder` (default `mail`). First-req scoops never file it into
  `NOTES`, tidy pins it in its existing direct-child slot, task split refuses
  it as a managed line, and task merge keeps it with the source task so the
  Gmail watch remains attached. A child checkbox under the wire is a checklist,
  not a requirement. Other link-only bullets remain notes.
- One of [Bob's warnings](task-anatomy.md#warnings) is a direct child too, and is
  treated the same way: no first-req scoop or tidy files it into `NOTES`, tidy
  pins it in its slot, task split refuses it, and task merge keeps it with the
  source task. The writer that put it there replaces or removes it. The same
  text deeper in the block is a note.
- A direct `sase` fence is one recipe child: the opener line carries the
  whole bounded extent, body and closer lines carry no rows, and the block
  never counts as authored prose. First-req scoops never file it into
  `NOTES`, tidy keeps it in the SASE zone with separators preserved, task
  split refuses it as a managed line and leaves the recipe on the original
  task, and task merge never copies it onto an unrelated task. A `sase`
  fence under a req, note, drawer, or log stays inert with its original
  parent, as do quoted fences and other languages. Extra info after `sase`
  is still a SASE candidate (`invalid_sase_opener`). A well-formed fence
  may name a machine as `sase @apollo`; an empty named fence is kept.
- Under a req, children keep authored order. Reqs and notes interleave
  freely there, and a req never gets its own `NOTES` drawer.
- Order is a writer rule plus `bob task tidy`, which runs on request and from
  bob tick's `tidy` step; it is never a validity rule.

**The NOTES rule.** A task that owns at least one req (any state, any depth)
keeps its notes in a `NOTES` drawer:

- The gesture that gives a task its **first** req files that task's loose
  direct notes into `NOTES` in the same write. Only the task's own notes
  move, never the answer, a warning, or notes attached to reqs or Gmail wires, and nested
  `#task` subtasks stay where they are. The write is previewed in capture and is one undo step in
  Obsidian. This is the "first-req scoop".
- Later Bob-written notes to a req-owning task file into `NOTES`. A capture
  note, a carry, and a promotion row all go through `note_home`.
- `@route+id#drawer` and explicit drawer bullets still win.
- Non-project zero-req tasks keep loose notes exactly as today (see below).
- Hand edits in Obsidian are never reshuffled while they are fresh. Tick tidies
  a note once it has been quiet for 10 minutes, and `bob task tidy` fixes drift
  on request.

A `- **Notes**` header is created only when a note lands in it: the scoop
moved at least one note, or a note is being written. A req-owning task with
no notes has no notes header. This keeps the Task Drawer contract: a drawer
is nonempty by construction. Reviewer decision `notes_drawer_birth =
with_first_note`.

On a project note's `^prj` task, `NOTES` is the note's `## Notes` section
rather than a task-child drawer. An existing `## Notes` or `## NOTES`
heading matches and keeps its authored spelling; a missing section is
created in Title Case (`## Notes`) with the same placement as an explicit
`@route+prj#notes` capture. Notes land as column-zero bullets. The
first-req scoop and `bob task tidy` move each loose direct note of the
`^prj` task (whole subtree) into that section, dedenting each line by the
task's child indent unit.

**Non-project zero-req tasks keep loose notes.** An implicit CLI note uses the
authored slot: after the leading children through the authored zone, before
the first drawer or trailing log. An existing `**Notes**` drawer does not
change that implicit home; an explicit `#notes` target still selects it. The
Obsidian headline and managed-line note shortcut keeps its existing preference
for an existing Notes drawer. New task blocks are ordered by zone when they
are created. Capture into an existing task inserts only the new child, so old
handwritten drift remains in place until `bob task tidy` repairs that open
task. A `^prj` task is the exception: its note home is always the project's
`## Notes` section, even before it owns a requirement.

### 3.1 Insertion slots

`insertion_offset(contents, task, kind)` returns a slot: the 0-based line to
insert before (the line count appends), the byte offset of that line, and the
indentation. The indentation is the first existing child's, else the note's
dominant indent unit under the task, else a tab. Blank lines inside a child's
extent travel with that child, and a slot never lands after a child's
trailing blank lines.

| Kind           | Slot                                                                                                                               |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `cancel-log`   | The task's first child, directly after the task line.                                                                              |
| `answer`       | After the last answer; else after the Cancel Log; else before the first child, or at the block end when empty.                     |
| `managed-link` | After the last Cancel Log, answer, or managed-link subtree; else before the first child. Finer ordering inside the zone is the link writers'. |
| `sase-block`   | After the last SASE block; else the managed-link slot.                                                                             |
| `req`          | After the last req's subtree; else the SASE-block slot (after the SASE block, else managed links).                                 |
| `authored`     | After the last leading child through the authored zone; if there is no such child, before the first child, or at the block end when empty. Stops before the first drawer or trailing log. |
| `drawer`       | Before the first Schedule, Work, Rotten, Reopen, or Agent Log; else the end of the block.                                          |
| `notes-drawer` | Before the first drawer; else the `drawer` slot.                                                                                   |
| `log`          | Before an Agent Log; else the end of the block.                                                                                    |
| `agent-log`    | The end of the block.                                                                                                              |

`note_home(contents, task)` answers where a Bob-written loose note files:
`loose` (a task with no reqs: the `authored` slot), `notes` (the task's
existing notes drawer, whatever its spelling), or `new-notes` (create
`- **Notes**`, first among the drawers, then file in it). `ensure_drawer`
routes through the same slots, so a created notes drawer lands first among
the drawers and every other created drawer keeps its place before the logs.

The link and log writers already agree with the zones, and a test pins that:
`blocks_insert_slot` and `relation_insert_slot` place BLOCKS, LINKS, and
LINKED FROM inside the managed zone, the Depends-On line is the first child
except after a Cancel Log and an answer, and a new managed log appends as the
last child, or directly before an [Agent Log](task-anatomy.md#agent-log).

### 3.2 Violations and tidy

`layout_violations` reports each child that sits after a child of a later
zone or below an Agent Log (`out-of-zone`), a `NOTES` drawer that is not first among the drawers
(`notes-not-first`) on any task, each answer after a task's first
(`duplicate_answer`), and, on a req-owning task, a loose note outside `NOTES`
(`note-outside-notes`).

`plan_tidy(contents, task, policy)` is a pure plan for one **open** task
block; a done or cancelled task is never tidied, because history is never
rewritten. It:

1. files a req-owning task's loose direct notes into `NOTES` (creating it
   only when a note moves), rebasing their indentation under the drawer.
   A direct `sase` fence is never a loose note, including on a `^prj` owner;
2. moves whole child subtrees into their zones, with a stable sort so authored
   order survives inside each zone, `NOTES` leads the drawers on every
   task, and an Agent Log ends the logs. Zero-req notes stay loose. Gmail wires and Bob's warnings keep their
   existing direct-child slot and do not participate in zone order. An unclosed
   SASE fence is pinned the same way, so moving it cannot swallow a later
   sibling;
3. rewrites a valid owned SASE fence into canonical form even when zone order
   was already correct: bare child-indented backticks, lowercase `sase` or
   `sase @machine`, a run of at least three backticks longer than every
   payload line that could close it. A well-formed empty hostless fence is
   omitted. A well-formed empty fence that names a machine is kept.
   Duplicate, unclosed, extra-info, or ambiguously indented candidates are
   left byte for byte.

It returns `None` when the block is already canonical, so a second run
reports nothing. The plan carries `moves` (the fewest subtrees that changed
place), `notes_filed`, and whether `NOTES` was created. A repair shifts the
lines below it, so a caller applies one task at a time and rescans.
`canonicalize_new_task_block` uses the same plan.

`set_sase_block(contents, task, machine, payload)` and `clear_sase_block`
are the shared Zone 4 writers later capture and transfer paths call. They
insert or replace exactly the owned fence at the `sase-block` slot, indent
every line structurally, and preserve the payload's logical bytes (blank
lines, tabs, trailing spaces, internal endings). `machine` and `payload` are
independent: an empty hostless payload omits the fence; an empty payload
that names a machine keeps a machine-only fence. Clearing an absent fence
is a no-op. A conflicting or malformed structure refuses as `sase_invalid`
and writes nothing.

`insert_answer(contents, task, block)` writes an answer and its details at the
`answer` slot. A task that already holds one refuses as `duplicate_answer`.

### 3.3 Requirement line writers

Each writer is a pure function over the whole note. The caller names the line
and the exact text it expects there (the preimage); a moved or edited line
refuses as `req_stale` rather than writing somewhere else. None of them ever
writes req completion.

- **`drop_req`** rewrites `[ ]` (or a flagged mark) to `[-]` and writes the
  reason as a Cancel Log, the first child of the req, in the task cancel
  shape: `- ❌ **CANCEL LOG**` over `- *YYYY-MM-DD HH:MM* — reason`, newest
  first. An empty reason writes no log unless the req already keeps one, which
  then gains `*YYYY-MM-DD HH:MM* — 🤷 no reason given`. A req under a done
  owner can be dropped (the post-close card does so). It reports how many
  descendant reqs went with it; their bytes are unchanged.
- **`restore_req`** rewrites `[-]` back to `[ ]` and keeps the log, the way
  reopening a task keeps its log.
- **`toggle_note_req`** is Ctrl+]. A note becomes a req: at depth 1 the line
  and its subtree move to the end of the reqs zone, and the task's first req
  runs the first-req scoop in the same write; deeper, the toggle happens in
  place. An entry of any recognized task drawer lifts the same way, and a
  drawer the gesture empties loses its header. A req becomes a note: a leaf
  converts in place at depth 2 or more; at depth 1 the line and its subtree
  move into `NOTES`, except the last direct req converts in place when the
  task keeps no recognized `NOTES` drawer. A `^prj` owner still files even
  its last req into `## Notes`, an existing `NOTES` drawer (any case) still
  receives the note, and an unrelated drawer does not count as `NOTES`. A
  req with descendant reqs refuses.

  The toggle translates a dated note's lead into the req's
  [birth minute](task-instants.md#requirements) and back, and it never
  mints a minute:

  - **Note to req.** A plain, unsigned `*YYYY-MM-DD HH:MM* — ` lead whose
    time is not `00:00` leaves the text, and its minute M passes the
    [write gate](task-instants.md#write-gate) against the new req's
    structural parent (the parent req's effective birth minute, else the
    task's valid `created_at`). M equal to that reference is redundant and
    the req stays plain; any other M, or an unknown reference, becomes the
    trailing `[created_at:: M]`, directly before any trailing `^anchor`.
    `- *2026-12-15 12:24* — foobar` under a task born at 12:12 becomes
    `- [ ] foobar [created_at:: 2026-12-15T12:24]`.
  - **Req to note.** A valid `created_at` becomes the canonical lead:
    `- [ ] foobar [created_at:: 2026-12-15T12:24] ^fb` becomes
    `- *2026-12-15 12:24* — foobar ^fb`.
  - **What stays verbatim.** Signed leads, `00:00` and date-colon
    backdates, and plain notes keep their bytes, and so does a lead under a
    recurring (`[repeat::]`) owner or on a note that already carries a
    `created_at`. A req whose text already opens with a lead, or whose
    field is invalid, keeps its field as written.
- **`insert_reqs`** inserts depth-1 req blocks (relative indentation, each
  opening with `- [ ] text`) at the end of the reqs zone and runs the
  first-req scoop when the task had no req before.

Capture uses `insert_reqs` for existing-task requirements. Task Merge uses it
for task containers too; see [Task Merge §4](task-merge.md#4-containers-and-the-strict-section-resolver).
A note-less
`@route+id` can mix requirement groups with notes: all requirement groups
are inserted in one write before its notes are planned, so the first-req
scoop sees only loose notes already on the task. The same-line form
`@route+id [ ] text` inserts that requirement and its authored children as
one block. A non-close `@route:id` or `^route:id` link followed by bullets
uses the same requirement grammar after the task link is staged. Later notes
in the same draft use the task's `NOTES` drawer.

| Code              | Refused when                                                              |
| ----------------- | ------------------------------------------------------------------------- |
| `req_stale`       | The line no longer holds the expected text.                               |
| `not_a_req`       | Drop or restore on a line that is not a requirement.                      |
| `req_dropped`     | Drop or toggle on a dropped req.                                          |
| `req_carried`     | Drop, restore, or toggle on a `[>]` stub: `Carried — open the linked task`. |
| `req_met`         | Drop or restore on a hand-ticked `[x]` req.                               |
| `req_excluded`    | Drop under a dropped or carried ancestor.                                 |
| `req_not_dropped` | Restore on a pending req: the owner's Ctrl+Enter copy.                    |
| `req_has_nested`  | Toggle to a note on a req with nested reqs.                               |
| `req_parent`      | Toggle under a note, a managed line, a checklist that is no req, or a drawer-shaped bullet that is not a recognized task drawer. |
| `not_a_note`      | Toggle on a drawer header, a nested task, or a managed line; the last req whose translated head would be a drawer, a Gmail wire, or one of Bob's warnings as a note; or a [refusal row that was filed](agents.md#refuse) into `NOTES`, and a req that would read as one there. |
| `req_depth`       | A write that would nest beyond `MAX_REQ_DEPTH`.                           |
| `req_state`       | Insert of a block that is not an open `- [ ]` req.                        |
| `req_empty`       | Insert with nothing to insert.                                            |
| `not_a_task`      | Insert under a line that is not a task.                                   |

Only creating writers refuse depth: drop and restore are state edits and work
at any depth.

### 3.4 Tidying task blocks

`bob task tidy [ROUTE...]` repairs layout drift on request. It runs
`plan_tidy` (§3.2) over every **open** `#task` block in the vault, so whole
subtrees move into their zones, a req-owning task's loose notes are filed
into `NOTES`, and zero-req notes stay loose above drawers. On a `^prj` owner
the notes home is the note's `## Notes` section (§3). Tick's `tidy` step is
the only background caller; capture orders newly created blocks, while
capture into an existing task does not repair unrelated drift. No writer and
no `bob task reconcile` reorders an existing block.

- **Scope.** Every note except archive history under `done/`, plus the
  always-excluded `_generated/`, `_templates/`, `_conflicts/`, and dot
  directories. Done and cancelled tasks are history and are never rewritten;
  an open subtask under a closed task is still tidied. Each `ROUTE` narrows the
  scope to one note: a capture route such as `bob` or `@bob`, or a
  vault-relative path with or without `.md`. A route that names no note
  (`unknown_route`) or a note out of scope (`route_out_of_scope`) exits 2
  before anything is planned.
- **Minute fields.** On an open `#task` line, tidy also repairs the
  `created_at` / `closed_at` minute companions
  ([Task birth and close minutes](task-instants.md#tidy-repair)): one out of
  canonical order or misplaced moves to its slot just left of the Tasks
  fields, and an invalid one is dropped. The task line is the only line this
  rewrites; closed lines keep their companions as history.
- **Recurring leaks.** On an open recurring `#task` line, tidy also
  strips leaked per-occurrence fields the spawn would drop:
  `[fresh::]`, `[keeps::]`, `[unblocked::]`, and `[created_at::]`.
  JSON lists them per task as `stale_fields`. Closed recurring lines
  keep every byte. The freshness scan reports the same leak as
  `recurring_stale_fields` ([Task freshness](freshness.md#4-evaluation)).
- **Req birth minutes.** Under an open owner, tidy also repairs each req's
  `created_at` ([Requirement repair](task-instants.md#requirement-repair)):
  a misplaced field, or duplicates with one minute, moves to the trailing
  slot before any `^anchor`, and any other invalid field is dropped. Only the
  req's own `created_at` bytes change. Reqs of closed owners keep every byte,
  and each fix is listed per task as `req_minutes` and counted in
  `minutes_repaired`.
- **One pass per note.** Tasks are planned top to bottom. A repair rewrites
  only lines inside its own block, so the pass rescans after each repair and
  resumes just below that task line; a nested subtask moved by its parent is
  repaired next, in the same run.
- **Dry run by default.** A bare run takes no lock, writes nothing, runs no
  Git, and does no sync. Human output groups the repaired tasks by note, each
  with a colored before/after excerpt of its block, and ends with
  `{t} tasks in {n} notes · {m} moves · {s} notes filed under NOTES`, plus
  `· {c} minute fields repaired` when a companion changed.
  `-f json` reports the same plan (`schema_version: 1`; see
  [JSON outputs](reference/json-outputs.md)); each task's `line` is where the
  task line sits after the repair.
- **Settle window.** `-s, --settle DURATION` leaves notes changed within
  `DURATION` (an integer from `1m` through `24h`) for a later run. A future
  modification time also counts as recent. Tick uses `--settle 10m`, so it
  tidies a note after it has been quiet for 10 minutes. This applies to both
  previews and `-a`; a pre-sync that just pulled a note leaves it for a later
  tick. The JSON has top-level `settle` and sorted `settling` paths, plus
  `counts.notes_settling`. A ROUTE that names a recent note reports it as
  settling rather than refusing it.
- **Apply.** `-a` takes the shared vault lock, pre-syncs, replans, writes every
  note guarded by its full preimage (a note edited since planning fails as
  `stale_note` and nothing is written), verifies that every rewritten note
  plans no further repair, makes one scoped commit
  `bob task tidy ({t} tasks in {n} notes)`, and post-syncs only when it
  committed.
- **Safety.** A planned note must keep every nonblank line exactly once,
  indentation aside, and may only add the `- **Notes**` headers it reports
  (or `## Notes` on a `^prj` owner). Direct `sase` opener and closer lines
  may canonicalize to a bare lowercase backtick fence, and a well-formed
  empty fence may disappear. A task line it repairs may differ only in
  its minute companions, leaked recurring per-occurrence fields, and
  the spacing around them. A note
  that fails the check, or that a second pass would still change, is left
  unchanged with a warning.
- **Idempotent.** A second run reports nothing.

Tick never touches done or cancelled tasks or anything under `done/`. Run
`bob task tidy -a` without `--settle` to repair every in-scope note now.

### 3.5 Renaming drawers

`bob task rename-drawer OLD NEW` renames or respells a drawer everywhere, as
one previewed, idempotent commit. The `REQUIREMENTS` → `Notes` migration (§9)
is one approved run of it; it is not a one-off script.

- **Names.** OLD matches by drawer key, so case and spacing do not matter.
  NEW is written verbatim as a bold task drawer and as the project note's
  `##` section title. A NEW rejected by `can_create_drawer` (for example, a
  reserved name or a title with `*` or a trailing `:`) and an OLD that names a
  managed line exit 2 before the vault is read.
- **Case-only respelling.** OLD and NEW may have the same drawer key. Each
  matching bold header is respelled in place. Project sections become
  `## NEW`, and links to those sections are repaired. Matching project sections become
  `## NEW`, and links to those sections are repaired. Repeated same-key headers
  stay separate and are never merged by this operation.
- **Scope.** Every `#task` drawer, whether its task is open, done, cancelled,
  or archived under `done/`, plus every eligible `##` section of a project
  note (the `^prj` task's drawers; structural sections never are). Ordinary
  headings in other notes, other heading levels, fenced code, quotes, and
  drawer-looking bullets that are not a task's direct child are left as
  written and listed as excluded. `_generated/` is never read, and
  `_templates/` hits are reported only, never edited.
- **Merge.** For different OLD and NEW keys, where one owner (a task, or a
  project note) already holds NEW, or holds OLD more than once, the containers
  become one at the earliest participating position, labelled NEW. The dry
  run lists each merge before it can be applied. Bodies follow in original order:
  repeated content, anchors, checkbox bytes, logs, and nesting are kept, and
  an entry moved from a differently indented drawer takes the kept drawer's
  indentation. A section body that is not a list follows a blank line. No
  bullet ever becomes a requirement.
- **Links.** `[[note#Old]]`, `![[note#Old]]`, and Markdown `note.md#Old`
  links into a renamed project note are repaired, nested heading paths
  included; block links (`#^id`) and links inside code never change. A link
  whose note cannot be resolved or was refused is reported and left as
  written.
- **Refusals.** A project note whose rename would leave a heading ambiguous
  is refused whole, with the reason: another heading already named OLD or
  NEW, two merged sections bringing the same subheading together, or a
  structural NEW such as `Events`. A note whose planned rename would drop or
  invent a line is refused the same way.
- **Report.** The dry run prints each change with a colored excerpt, then
  the refused notes, excluded lookalikes, unresolved links, and template
  hits, and ends with
  `{d} drawers ({o} open · {c} closed · {a} archived) · {s} project sections · {m} merges · {l} links repaired in {n} notes`.
  `-f json` reports the same (`schema_version: 1`; see
  [JSON outputs](reference/json-outputs.md)).
- **Apply.** `-a` takes the shared vault lock, pre-syncs, replans, writes
  every note guarded by its full preimage, verifies that nothing replans,
  makes one commit `bob task rename-drawer: OLD → NEW ({n} notes)`,
  post-syncs only when it committed, and refreshes the drawer catalog. A
  second run reports nothing.

## 4. Rendering

**Mark.** A requirement wears one diamond where its checkbox was, at every
depth. Indentation alone shows depth: the mark sits in a constant **1em**
slot with the existing `0.24em` trailing margin, so depth-1 text does not
move and deeper requirements come back into line. The diamond is drawn at
**0.92em**, centered in the slot. Plain-text surfaces print the `req_glyph`
fallback for the row's state: `◇` for pending, moot, excluded, and
flagged; `◆` for met; `⊘` for dropped; `→` for carried. Listed rows are
Pending, so the human card prints `◇`; met rows are reported through the
`✓` receipt, never listed.

**Ink.** The diamond uses the owner's `#task`-mark ink: its type hue
through the same per-hue and per-state rules (including `inherited`,
`explicit`, `muted`, `unconfigured`, and `repair`), or the identity teal.
Bob Mac Capture uses the identity teal everywhere. Ink never encodes
state.

**Links.** A link to a requirement wears the same diamond before the link
text, always in the identity teal
([Links to requirements](task-link-marks.md#requirements)).

**Shape grammar.** Identity by shape, state by fill: a square for a task,
a ring for a Task Link, a **diamond** for a requirement, a tray for a
drawer, a dot for a note. The full role table, marker grammar, and the
guarantee that only note bullets wear the dot live in
[Task anatomy](task-anatomy.md).

**Geometry.** Every mark uses a 16×16 viewBox, `fill="none"` unless
stated, `stroke="black"`, `stroke-width="1.75"`, and round caps and joins,
the stroke family of the `⌗`, the book, and the rings:

| Mark | Path |
| ---- | ---- |
| Hollow | `M8 1.7 14.3 8 8 14.3 1.7 8Z` |
| Filled | the hollow path with `fill="black"` and the same stroke |
| Slashed | the hollow path plus `M4.4 11.6 11.6 4.4` |
| Arrow | `M2.4 8h10.4M9.2 4.3 12.9 8 9.2 11.7` |

**State styling.** All of these rules are scoped to `[data-bob-req]`:

| State | Mark | Mark opacity | Text |
| ----- | ---- | ------------ | ---- |
| Pending (`[ ]` under an open owner) | hollow, owner ink | 0.9 at rest, 1 on hover | normal |
| Met (owner done, or a hand-ticked `[x]` / `[X]`) | filled | 0.62 | muted, **never struck** |
| Moot (owner cancelled) | hollow | 0.42 | muted |
| Dropped (`[-]`) | slashed | 0.55 | muted and struck; Cancel Log beneath |
| Carried (`[>]` stub) | arrow, in the slot | 0.9 | normal; the stub's wikilink keeps its live Task Link ring |
| Excluded (an ancestor is dropped or carried) | hollow | 0.42 | muted, not struck |
| Flagged (pending, with any other hand mark such as `[?]`) | hollow, repair orange | 0.9 | normal |

Derived-met and hand-ticked-met rows look identical. No requirement row
ever wears a lane tint, rail, or gradient from the vault's
`task-statuses.css`: a requirement has no lane. There is no progress
fraction and no "Requirements" container.

**Labels.** The tooltip and accessible label are identical strings, never
containing `::`:

```text
Requirement of “{Owner}” · {State}[ · level {d} when d ≥ 2][ · goes with “{Ancestor}” when Excluded]
Met when this task closes. Drop it or make it a task if the scope changes.
[Alt+[ drop · Ctrl+Shift+T own task]   ← pending only
[Alt+] restore]                         ← dropped only
```

`{State}` is one of `Pending`, `Met`, `Moot`, `Dropped`, `Carried`,
`Excluded`, or `Flagged [{c}]`.

**Click guard (Obsidian).** A click, tap, or mousedown on a requirement
mark never toggles it and never writes. It shows one Notice:

| State | Notice |
| ----- | ------ |
| Pending, Flagged | `Requirements are met when “{Owner}” closes — Ctrl+Enter on the task` |
| Met | `Met with “{Owner}”` |
| Moot | `Moot — “{Owner}” was cancelled` |
| Dropped | `Dropped — Alt+] restores it` |
| Carried | `Carried — open the linked task` |
| Excluded | `Goes with “{Ancestor}”` |

Unchanged interaction: the Live Preview cursor reveal of the raw `- [ ] `,
and the tag-marks session toggle that restores native checkboxes.

**Mechanics (Obsidian).** Four mask variables live on `body` (pending,
met, dropped, carried); the old 32×16 run mask and the sixteen
depth→count rules are gone. The checkbox `input` is the 1em slot and the
hover-halo host (`appearance: none`, `border-radius: 999px`,
`pointer-events: auto`, `cursor: default`); the glyph lives in
`input::before` in `var(--bob-req-ink)`, centered at 0.92em, with
`print-color-adjust: exact`. `input::after` (including `:checked::after`)
is suppressed on requirement rows, so theme or snippet check, dash, and
arrow glyphs never bleed through. `[data-bob-req-state]` picks the mask
and opacity; flagged is
`[data-bob-req-state="pending"]:not([data-task=" "])`. The carried
line/`li` `::after` arrow is gone, and excluded rows fade their mark.
Lane backgrounds, gradients, and rails are reset on every
`[data-bob-req="true"][data-task]` line and `li`, with
`--checklist-done-decoration: none` and no line-through on `[x]` / `[X]`
rows. Hover brings opacity to 1 with a 14% ink halo over 120ms;
`prefers-reduced-motion` removes the transition. Under
`@media (forced-colors: active)` the glyph draws in `CanvasText`
(`GrayText` for faded states) with `forced-color-adjust: none`. Labels
(`aria-label`, `data-tooltip-position="top"`, `aria-readonly="true"`) sit
on the input; no `title` anywhere, so no OS tooltip leaks over the prose.
Turning tag marks off clears rendered rows' `data-bob-req*` attributes,
labels, and saved originals. The shared `span.bob-req-mark[data-state]`
falls back to the Unicode character with ledger-tools styles off.
Everything stays gated by `body.bob-task-tag-marks`.

**Mac.** The draft editor keeps the real `[ ]` bytes visible as a teal
chip (a `.requirementMarker` palette wash at the record-route levels);
nothing is ever hidden, and caret moves never repaint. The live preview,
the idle agenda, and the Pull-In card draw one requirement mark from the
`req` annotation bob reports on each line — never by sniffing `[ ]` — as
a teal SwiftUI `Shape` with the geometry and state opacities above. A
pre-annotation `bob` keeps its old look; nothing fails to decode.

**Cards.** Each successor-card row starts with the staged-outcome mark
(`◇` by default and for Met, slashed for Drop, `→` for Own task or Pull
in); rows indent by depth, which is now the only depth cue, and the group
heading starts with a pending mark. A requirements-only card uses the
Lucide `diamond` icon. The human CLI card prints `◇` before each row's
card number and text, indented by depth. The footer summary
`reqs ✓{met} ⊘{dropped} →{carried}` is unchanged.

**Wire values.** `pull_in.groups[].copy.glyph` is the semantic token
`"requirement"` (like `relation` and `note_pull`), never a drawn mark. A
row's `run` is the plain-text fallback mark (`"◇"` on every listed row;
the key name is historical). `copy.scope` reads `1 requirement`,
`{n} requirements`, or `{n} requirements in {b} branches`. The human met
line equals the met receipt (`✓ {n} requirements met with “{S}”`). The
teaching line is `Met when this task closes. Drop it or make it a task if
the scope changes.` Capture preview block lines and idle-agenda lines add
optional `req: {depth, state}` on requirement rows, omitted otherwise.

**Birth minutes on the card.** A row's `req.text`, its consequence copy,
and every receipt use the
[semantic req text](task-instants.md#semantic-req-text), so a req's
`created_at` field, anchor, or converted note lead never reaches them. A
req with a valid birth minute adds `req.created_at`
(`YYYY-MM-DDTHH:MM`), and the preview and agenda `req` objects add the same
optional `created_at`. The human card prints it after the text as
`◇ 2 Handles CRLF + Dec 18`, labeled from the current day. See
[Requirement readers](task-instants.md#requirement-readers).

## 5. Authoring

A `- [ ] text` bullet is a req wherever its structural parent is a task or
a req: under a new task item, under a note-less `@route+id`, nested under a
req bullet at any depth, nested under a project-note capture's task bullet,
and in the same-line `[ ]` form. A plain bullet under a req bullet is a note
of that req. Capture's authored depth is numeric; levels past 2 are admitted
only beneath a req chain. The `..` alias and Ctrl+G T from the canceled
epic are **not** built.

Each refusal is reported on the bullet's byte range in `capture-parse` and
as a `code` in `bob capture` errors:

| Code         | Situation                                        | Copy                                                              |
| ------------ | ------------------------------------------------ | ----------------------------------------------------------------- |
| `req_in_drawer` | inside a drawer bullet or on a `#drawer` route | `Drawers hold notes — put the requirement directly under the task` |
| `req_parent` | under a note bullet                              | `A requirement needs a task or requirement directly above it`      |
| `req_state`  | pre-checked (`[x]`, `[-]`, or another mark)      | `Requirements start open — they're met when the task closes`      |
| `req_link`   | a Task Link whose anchor resolves only to a req line | `Requirements aren't planned — link “{Owner}”, or Ctrl+Shift+T makes it a task` |
| `req_depth`  | beyond `MAX_REQ_DEPTH`                           | `Requirements nest at most 16 deep — carry this branch into its own task` |

Notebook routes still refuse checkboxes, and `@route` task lists still strip
`[ ]` from the list bullet itself.

Positions, deeper nesting beneath req chains, the `req_marker` span with its
`depth`, and the `req_in_drawer`, `req_parent`, `req_state`, and `req_depth`
refusals shipped with capture grammar 29 (see
[Requirement bullets](capture.md#requirement-bullets)). New-task, list,
Pomodoro-created, and project-note-row writes place admitted requirements in
the reqs zone with the NOTES rule (`notes_drawer_birth = with_first_note`).
Existing-task writes (`@route+id` requirement groups and the same-line
`[ ]` form) also use the reqs zone, with one first-req scoop on an existing
target. Capture previews the scoop and reports the number of requirements
added. A Task Link whose anchor names a requirement refuses with `req_link`;
link the owning task or carry the requirement into a task.

**Pasted text never becomes a requirement.** Text copied from outside
writers (gcal descriptions and private notes, gkeep, gmail, highlights, ref
tasks) escapes a bullet-start checkbox as `\[` (`- \[ ] item`). It renders
the same words and is never a checkbox. (Shipped in the `reader-hardening`
phase.)

The typing rewrite `expand_req_marker` works on `--cursor` typing at an
eligible bullet start: typing the space in `- [` rewrites the marker to
`- [ ] `, with the caret after it. It is one native, undoable edit. A `]`
typed immediately after an expansion is absorbed, and so is a space typed
immediately after that `]`; absorption stops at the first other keystroke
or caret move. Backspace with the caret right after a bullet-start `[ ] `
removes the whole marker and leaves `- `. Paste, templates, and
`bob capture` never rewrite. (bob's rule shipped in the `capture-reqs`
phase; the Obsidian typing assist lands with `obsidian-gestures` and the Mac
with `mac-authoring`.)

**Obsidian gestures.** In Obsidian the shipped requirement gestures work on
the req line under the cursor (fenced, quoted, frontmatter, drawer,
note-nested, and managed-line checkboxes are never reqs). Every write lands
as one undo step; a refusal writes nothing and shows its copy:

| Gesture | On a req line |
| ------- | ------------- |
| Ctrl+] | Toggles the req back into a note (at depth 1, filed into `NOTES`, except the last req with no `NOTES` drawer converts in place) or a note into the reqs zone; a drawer note lifts into the reqs zone, and an emptied drawer header goes; the first req of a task scoops loose notes into `NOTES` and reports `◇ First requirement` (plus `· filed {n} note(s) under NOTES`); a note's `*YYYY-MM-DD HH:MM* — ` lead and the req's birth minute translate into each other (§3.3) |
| Alt+[ | Opens a reason prompt (`Why drop it? (optional)`) and drops the req with its nested branch; reports `⊘ Dropped “{T}”` (plus `· {k} nested go with it` when `k > 0`) |
| Alt+] | Restores a dropped req (`↺ Restored “{T}”`); on a pending req refuses with the owner copy below |
| Ctrl+Enter | Refuses — `Requirements are met when “{Owner}” closes — Ctrl+Enter on the task` |
| Space | Opens the owner's Task Card |
| Alt+N, Alt+F, Ctrl+Alt+F, Ctrl+Shift+], Ctrl+Shift+Enter, counted cycles, other lane/schedule gestures | Refuse — `Requirements have no lane or schedule — Ctrl+Shift+T makes it a task` |
| Any gesture on a carried `[>]` stub | Refuses — `Carried — open the linked task`, and never deletes the stub's link |
| `o` / `O` | Continues any req line with `- [ ] `, never copying `[-]` or `[>]` |
| Typing `- [` then space | Expands to `- [ ] ` on any list-item start (autopair on or off, Vim insert included); a `]` typed right after the expansion is absorbed, and so is a space typed right after that `]`; Backspace right after a bullet-start `[ ] ` removes the whole marker; one Undo returns the plain-space bytes; the typed req takes its birth minute like an `o` req |

`o` on the owner task's headline opens a new req at the end of the reqs zone.
On a task's first req it runs the first-req scoop in the same undo step. `O`
continues reqs only from a req line. A req it writes on an existing task gets its [birth minute](task-instants.md#write-gate) when you leave insert; reqs written in the new task's `O`, `Ctrl+[`, `o` creation session stay plain.

A line that changed under an open prompt refuses with `The line changed —
try again`. In Obsidian, Ctrl+Shift+T on a requirement carries it now through
Navigation Hotkeys `api.taskSplit`, using the bytes in §6 and landing on the
new task; Ctrl+O returns to the requirement. The managed Done close card offers
the same Carry choice after the owner closes. (Shipped in the
`obsidian-gestures` and `obsidian-close-card` phases; see [Task Status
Cycler](reference/plugins/task-status-cycler.md), [Navigation
Hotkeys](reference/plugins/bob-navigation-hotkeys.md), [Block ID
Prompt](reference/plugins/block-id-prompt.md), and [Task
Card](reference/plugins/task-card.md).)

## 6. Carry: a req becomes its own task

Carry reuses [Task Split](task-split.md) (`src/native/task_split/`); the
requirement side lives in `task_split/carry.rs`.

- **What can be carried.** Any open req at any depth: `[ ]` or a flagged
  mark, Pending under an open owner. The owner may already be closed (the
  post-close card carries under a done task, as it drops there).
- **What is refused.** Dropped, carried, and hand-ticked `[x]` reqs get
  `split_not_splittable` with copy for that state (`Dropped — restore it
  first`, `Carried — open the linked task`, `Checked box — split an
  unchecked note instead`). An Excluded req gets `split_req_excluded`: `Its
  parent requirement was dropped — restore it first` (or `… was carried
  into its own task — it goes with it`).
- **The new task.** It is a birth:
  `- [ ] #task <text> [created_at:: M] [created:: today] ^<id>`, where M is
  the carrying gesture's minute (the Close Card's capture draft clock, or
  the Navigation Hotkeys carry's witnessed minute) and is written only on
  `today`'s date (see [birth minutes](task-instants.md#witness-rule)). A
  trailing `^anchor` is reused as the ID. It goes **after the owner's
  block**, at the owner's indentation; a daily-note owner uses Task Split's
  daily-note rules (its `[root::]` note's `## Tasks`, else the inbox).
- **The branch travels whole.** Descendant reqs become the new task's reqs,
  and re-indentation rebases their depth. The block is laid out through
  `task_block_layout`: the back-link in the managed-link zone, and, when
  the branch brought descendant reqs, the req's direct notes filed into
  `NOTES` (created only when a note lands in it). A leaf req's notes stay
  loose notes of the new task.
- **The stub.** The req line becomes `- [>] [[#^id|Alias]]`, or the
  cross-note form, at the same position. The alias follows Task Split's
  rules. The stub is still a req row, so a req with a valid
  [birth minute](task-instants.md#requirements) keeps it:
  `- [>] [[#^id|Alias]] [created_at:: M]` (reviewer decision
  `carry_stub_keeps_field = yes`), and the owner's scope timeline survives
  the carry. An invalid field does not survive, and the new task's title
  never carries one.
- **The back-link.** The new task gets
  `🪢 LINKED FROM: [[Owner]] (💬 mentions)`, naming the real owner.
- **No inheritance and no dependency.** Nothing is inherited. Carry never
  adds a dependency to the old owner; `&` / Ctrl+Shift+B says that
  explicitly when wanted.
- **Overlaps.** Selecting an ancestor and one of its descendants together
  is refused (`split_overlap`). Carry the ancestor; the descendant travels
  with it.
- **Library entry.** `carry_req(snapshot, owner, row_key | line_digest)`
  carries one req named by its close-card row key (only the
  `/req/<path>~<8-hex>` suffix is matched) or by a line and its digest.
  Carry and the close card hash the same semantic req text (the text
  without a valid [birth minute](task-instants.md#semantic-req-text) and a
  canonical note-stamp lead; see [row
  identity](task-dependencies.md#1225-requirements-on-the-successor-card)),
  so a card key always names the row carry finds. It
  returns the created task's path, line, and block ID, the whole split
  plan, and a **move map** from old descendant lines (the owner's note,
  before) to new ones (the new task's note, after), which the close card's
  jump landing uses. A stale key or digest refuses as `split_stale_ref`, a
  line that is no req as `not_a_req`.

The SP32–SP50 and SP75–SP77 cases in `tests/fixtures/task_split/vectors.json`
pin carry byte for byte, the stub's kept birth minute included (see
[Task Split](task-split.md) §6).

## 7. The close card

A managed Done gesture opens the Obsidian card when its closing set includes a
non-recurring task with at least one Pending req. This covers the local
Ctrl+Enter toggle, `completeTaskAtCursor`, single and counted cycles into Done,
and managed Done callers that pass their pre-close
`context.reqCloseOwners` snapshots. Idless owners are included without
minting a block ID; an idless owner with no Pending req keeps the ordinary
no-extra-scan close path. The card requires Navigation Hotkeys picker API v6;
with an older or missing picker the close still succeeds and req bytes stay
untouched.

One `requirements` group per owner, placed first, lists every Pending req in
document order, indented by depth, with the diamond, text, and consequence strip.
A branch folds only when its root gets drop or carry. Keys: Ctrl+X met,
Ctrl+Shift+X drop with an inline reason, Ctrl+Shift+T carry into its own task,
Space/Tab carry plus pull-in, and Ctrl+J jump pin. Overlapping picks are
refused on the row, and stale rows (reordered, re-indented, or edited
duplicates while the card is open) refuse as `req_close_stale`. With no flags,
Pending reqs are Met with no write. Only changes inside the owner block count
as stale; edits elsewhere in the note, such as frontmatter count refreshes,
never refuse. Esc dismisses the card without changing req bytes.

Applied Drop, Carry, and ordinary offer-close writes show receipts and one
guarded Undo. Undo restores the requirement writes and ordinary offer-close
writes together while every affected note still matches its recorded
postimage; it keeps the initiating owner Done. A same-day Ctrl+Enter reopen changes the
owner's task status and takes back any untouched successor links recorded by
the close pass, but it does not reverse the card's Drop or Carry verdicts.
Use the receipt's guarded Undo to restore those req bytes. API line numbers are
1-based; they become 0-based only when a caller reads or moves an Obsidian
editor cursor. (Shipped in `obsidian-close-card`; the normative wire contract
is [Task dependency
links](task-dependencies.md#1225-requirements-on-the-successor-card)
§12.25, with [shared vectors](task-dependencies.md#1226-rv-requirement-close-vectors)
§12.26 and the fixture roster in §10.)

Bob Mac Capture presents these as requirement rows ahead of ordinary offers.
An untouched Return defaults each row to Met, and Shift-Return downgrades a
staged Carry-and-pull to Carry. The app submits the complete draft in one
guarded capture and renders Bob's receipts. See the [Mac keyboard reference](reference/mac-capture/keyboard.md#successor-choices);
the flags, response shape, and refusal contract remain defined in §12.25.

## 8. Promotion moves the boundary one level

Ctrl+Shift+Alt+N seeds the new project note from the task's direct
children: outer Pending reqs become `## Tasks` rows (their descendant reqs
stay reqs), dropped roots become `[-]` rows, legacy `[x]` rows keep their
mark, `[>]` stubs become `## Notes` lines verbatim, and loose notes plus
`NOTES` merge into one `## Notes` section — even on tasks with no reqs. An
[answer](task-anatomy.md#answer) becomes a `## Notes` bullet too, without its
marker.
A req's [task-note stamp](capture.md#task-note-stamps) is dropped from the new
row's title, and so is its `[created_at::]`
[birth minute](task-instants.md#requirements), with or without
bob-ledger-tools: the row is a new task born at the promotion minute, so it
gets its own `created_at` when the gesture witnesses one. Descendant reqs
that stay reqs keep their fields. (Shipped in the `promotion` phase.)

## 9. Vault migration

`bob task rename-drawer REQUIREMENTS Notes` (§3.5) retires the old name
everywhere (open, closed, and archived tasks, plus `^prj` `## Requirements`
sections, which become `## Notes`), preserving content. Where the owner already has a different-key `Notes` drawer or
section, the dry run previews the merge before apply, and heading links are
repaired. One `bob task tidy` pass (§3.4)
then repairs open task blocks into canonical order. Both run as gated,
previewed, one-commit writes. (Shipped in the `drawer-rename`, `task-tidy`,
and `vault-migration` phases.)

## 10. Vectors

- **RQ** (`tests/fixtures/task_reqs/vectors.json`): the recognizer — owner
  and depth, every mark under open/done/cancelled owners, excluded
  descendants, the depth bound, anchors, whole-token `#task` matching, row
  keys (including semantic keys for stamped, anchored, and duplicate-titled
  reqs, `RQ26`–`RQ28`), subtree ends, note ranges, and fenced examples
  (`RQ29`–`RQ31`).
- **RL** (`tests/fixtures/task_reqs/layout.json`): insertion slots,
  violations, tidy before/after, and note homes (§3.1–§3.2): Cancel Log,
  nested tasks, mixed indentation, drawers, fenced lookalikes, and a
  req-owning `^prj` task's `## Notes` home (`RL53`–`RL61`), including bold
  `**Notes**` drawer reuse (`RL61`), the answer's slot, drift, duplicate, and
  tidy (`RL89`–`RL104`), Bob's warnings keeping their slot (`RL105`–`RL109`),
  and SASE zone tidy
  (`RL76`–`RL88`): bullet and mixed-case canonicalization, empty hostless
  omission, empty named-machine keep, invalid extra-info identity, unclosed
  pinning, first-req and `^prj` scoops that leave the recipe, and
  duplicate-fence byte identity.
- **RW** (`tests/fixtures/task_reqs/writes.json`): drop, restore, toggle,
  insert, the first-req scoop, the `with_first_note` NOTES birth (created
  headers are `- **Notes**`; pre-existing `- NOTES` headers are reused
  as-is), CRLF notes, every refusal code (§3.3), the `^prj` `## Notes`
  writers (`RW54`–`RW57`, `RW91`), the Ctrl+] birth-minute translation in both
  directions (`RW70`–`RW85`, `RW92`), and the last-requirement in-place rule
  (`RW31`, `RW86`–`RW93`): an in-place edit keeps its line versus inserting a
  new note at the tail, with the existing-drawer and `^prj` exceptions; and the
  drawer-lift boundary rules (`RW35`, `RW58`–`RW68`, `RW94`–`RW99`), including
  headings, column-0 prose/rules, same-indent non-list lines, internal blank
  lines in nested subtrees, and CRLF zero-req scoops. Zone 4 SASE set, replace,
  clear, empty omission, `sase_invalid`, first-req insert around a recipe, and
  a bullet-opener toggle refusal, and named-machine set are `RW100`–`RW110`.
  First-req insert, toggle, and SASE set beside an answer are `RW111`–`RW115`.
  First-req scoops and toggles beside one of Bob's warnings, and on a refusal
  row that was filed, are `RW116`–`RW124`.
- **SP32–SP50, SP75–SP77** (`tests/fixtures/task_split/vectors.json`):
  carry — `[>]` stubs (keeping a valid req birth minute), whole-branch moves
  with rebased depth, the NOTES rule on the new task, move maps, daily-note
  owners, and the carry refusals (§6).
- **RV** (`tests/fixtures/req_close/vectors.json`): close-card row building,
  verdict bytes, overlaps, staleness, jump landings, and copy strings —
  inventoried in [Task dependency
  links](task-dependencies.md#1226-rv-requirement-close-vectors) §12.26.
  (Added in `close-engine`.)
- **Twins**: the Task Status Cycler, Navigation Hotkeys, and Block ID Prompt
  run the RQ/RL/RW vectors above through byte-identical JavaScript twins of
  this contract (the cycler and nav hold all three; Block ID Prompt holds
  RQ). `bob-cli` stays the authority: a behavior difference is a twin bug,
  never a vector edit. (Shipped in the `obsidian-gestures` phase.)
