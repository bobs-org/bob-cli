# Split bullets out into tasks

Splitting promotes bullets that grew into real work — a meeting note, a
task's note, a Future Work entry — into tasks of their own.
[Demote a task](task-demote.md) to put it back on its row with the same block ID.
A [merge](task-merge.md) keeps a cancelled copy of the task. A
[move](task-move.md) keeps it a task in another note.

This file is the contract every implementation cites. The Rust side is
`src/native/task_split/plan.rs` (pure planner), surfaced as
`bob task split` and the Obsidian Ctrl+Shift+T gesture. The JavaScript twin
ports the planner against the copied vectors. If an implementation disagrees
with a vector, fix this doc first in the same change.

## 1. What is splittable

A splittable bullet is one of:

- a **first-level authored note** of a task;
- a **drawer entry**, meaning a first-level bullet inside a drawer;
- a **[task requirement](task-requirements.md)** at any depth, together with
  its whole branch (carry, §6 there);
- a **section bullet**, meaning a column-0 bullet under an eligible H2 with
  no owning task.

It must be a plain bullet with non-empty text once its `^anchor` is removed.
An unchecked `- [ ] text` without `#task` directly under a task is a
requirement; an unchecked checkbox anywhere else a note may sit (a drawer
entry, for example) splits like any note and becomes an open task.

A requirement is a candidate whatever its state, so a cursor on it never
falls through to an ancestor, but only an **open** requirement (`[ ]` or a
flagged mark such as `[?]`) that no dropped or carried ancestor excludes can
be carried. Its owner may already be closed: the post-close card carries
under a done task, exactly as it drops there. Requirement candidates nest,
so a line belongs to the **innermost** candidate whose branch holds it: a
cursor on a requirement's note carries that requirement, and a line
selection selects the innermost candidate of every line it touches. Count
mode walks siblings under the same structural parent only. A requirement
line given as the owner names its root owner, the real task its chain hangs
off.

These are never splittable, and each gets a teaching notice or code:

| Line | Code |
| --- | --- |
| a `#task` line | `split_already_task` |
| a stub (a bullet whose only content is one task link) | `split_stub` |
| a drawer title | it opens the picker instead |
| a task-owned `sase` fence, including any line inside it | `split_managed_line` |
| a task's [answer](task-anatomy.md#answer) | `split_managed_line` |
| any managed line (Depends-On, BLOCKS, LINKS, LINKED FROM, any log, a Gmail wire, one of [Bob's warnings](task-anatomy.md#warnings)) | `split_managed_line` |
| a Pomodoro line | `split_managed_line` |
| a checked checkbox, including a hand-ticked `[x]` requirement | `split_not_splittable` |
| a dropped `[-]` requirement | `split_not_splittable` |
| a carried `[>]` requirement stub | `split_not_splittable` |
| a requirement under a dropped or carried ancestor | `split_req_excluded` |
| a requirement selected together with one of its ancestors | `split_overlap` |
| a bullet whose [ID is on another row too](#block-ids), or that holds such a row | `split_duplicate_id` |

A direct task-owned `sase` fence is not a candidate, even when its payload looks like
list items, requirements, links, or block IDs. Splitting a nearby note or requirement
leaves the recipe on its original task. Deeper fences remain ordinary content of the
note or requirement that contains them.

The answer is not a candidate either, and a count split skips it. It stays with its
details on the original task.

## 2. What it writes

- **The new task.** `- [ ] #task <bullet text> [created:: today] ^<id>`,
  which is exactly the line capture writes for a new task with a minted ID.
  It therefore enters the NEW tier.
  - A split is a birth, so every new task also carries its
    [birth minute](task-instants.md#witness-rule) from the gesture's one
    clock sample, the same sample its `today` comes from:
    `- [ ] #task <bullet text> [created_at:: M] [created:: today] ^<id>`.
    Every task one split creates shares that minute. `bob task split`
    samples its clock once per run, retries included, and the Close Card's
    requirement carry uses the capture draft's clock. The planner writes M
    only when the resolver accepts it, so a minute on another day than
    `today` leaves the line date-only.
  - The Navigation Hotkeys gesture (and its requirement carry) keeps M
    only when the bob-ledger-tools `taskInstants` resolver reads it back.
    Without bob-ledger-tools, or with no minute input, its bytes are
    unchanged.
  - An existing trailing `^anchor` on the bullet **becomes** the task ID, so
    links to it now resolve to a task. Otherwise the ID is minted with
    `mint_block_id` against the destination note's used IDs and those of the
    rows that travel there with it.
  - Every bracketed inline field (`[key:: value]`, any key, anywhere in
    the text) is dropped from the new title, stub alias, and minted ID. A
    bullet's own `[created::]`, `[created_at::]`, `[closed_at::]`, or
    `[fresh::]` therefore never reaches the new task, where an older
    `[created::]` would outrank its `[created:: today]`. An `^anchor`
    written before the fields still becomes the task ID. A bullet with
    nothing but fields has no text to split. Parenthesized `(key:: value)`
    fields stay, because Dataview renders their value inline as prose.
  - A canonical note-stamp lead (`*YYYY-MM-DD HH:MM* — ` or the signed
    `*YYYY-MM-DD HH:MM · 🤖 NAME* — ` form) is dropped from the new title,
    stub alias, and minted ID after the checkbox is parsed and before the
    stub check. Date-colon leads and malformed stamps stay. Children keep
    their bytes, inline fields included.
  - The bullet's children travel byte-for-byte, re-based one level up. An
    plain uppercase child with notes therefore remains ordinary content under the new task's
    drawer.
  - Nothing is inherited from P: no priority, schedule, dependencies, lane,
    freshness, or explicit type. Content is never re-parsed as capture
    grammar.
- **The stub.** The bullet's head line is replaced, at the same position and
  indentation, by `- [[#^id|Alias]]` (or `- [[note#^id|Alias]]` across notes,
  in Bob's canonical link form). The alias is the bullet text with:
  - the `^anchor` and inline fields removed;
  - wikilinks and Markdown links flattened to their display text;
  - `**`, `__`, `==`, `~~`, and backticks removed;
  - `|` replaced by `/`, `[` and `]` dropped, and whitespace collapsed;
  - truncation at 80 characters on a word boundary with `…`.

  A split drawer entry is replaced inside its drawer, so the drawer is never
  emptied.

  A carried requirement keeps its place as a **`[>]` stub** instead:
  `- [>] [[#^id|Alias]]` (or the cross-note form) at the same position and
  indentation, with the same alias rules. Its owner keeps the requirement as
  Carried, and the stub's link shows the new task's lane in place.

- **A carried branch.** The requirement's whole subtree travels. Its
  descendant requirements become the new task's requirements, and
  re-indentation rebases their depth (depth is computed, never stored).
  The new block is laid out through `task_block_layout`
  ([Task requirements](task-requirements.md) §3): the back-link sits in the
  managed-link zone (after a kept Cancel Log), and when the branch brought
  descendant requirements, the requirement's direct notes file into `NOTES`,
  created only when a note lands in it. A leaf requirement's notes stay
  loose notes of the new task. Authored order survives inside each zone.
  Nothing is inherited and no dependency is added to the old owner;
  `&` / Ctrl+Shift+B says that explicitly when wanted.
- **The move map.** Each carried requirement reports every moved
  descendant line: its 1-based line in the owner's note before the write
  and its 1-based line in the new task's note after it. The close card's
  jump landing follows a pinned row through it when an ancestor's carry
  moved that row.

- **The mention.** Each new task gets
  `- 🪢 **LINKED FROM:** [[P]] (💬 mentions)` at `relation_insert_slot`, in
  the same write. If P lacks an `^id`, one is minted silently on P's line in
  the same write, free in P's own note. With
  `relations.linked_from_mentions: false` (or `linked_from_lines: false`), the
  line is omitted; reconcile converges either way.
  - A section bullet has no owning task, so it yields no mention.
- **Placement.**
  - New tasks go directly after P's whole block (whatever follows it), at
    P's indentation, in bullet order. That is one note and one transaction.
  - When P lives in a **daily note** (an Event Task or `^gtd`), new tasks go
    to the `## Tasks` intake of P's `[root::]` note, or else the default
    inbox, because daily notes hold no ordinary tasks. That is a cross-note
    write.
  - Section bullets go to their own note's `## Tasks` intake. `## Tasks` is
    appended when missing, as the move engine does for areas.
- **Selection order.** Picks may be non-contiguous. New tasks are always
  written in document order.
- **The walk and the cursor.** Split never answers or advances the `]s`
  walk. In Obsidian, the cursor lands on the first new task, and `Ctrl+O`
  returns.

### Block IDs {#block-ids}

An ID is in use when any live row of a note ends in it. Case does not matter,
because Obsidian opens `[[note#^QA]]` and `[[note#^qa]]` as one link. A line in
the frontmatter, a code fence, or a multiline comment is not live.

- A row that travels keeps its own ID, whether it is the bullet, a nested
  requirement, or a note.
- When the new task goes to another note that already uses one of those IDs,
  the row that travels takes the next free number there (`^bucket` becomes
  `^bucket-1`). Links to it follow, in every note.
- When the owner's note itself uses one of those IDs twice, the split is
  refused (`split_duplicate_id`), because a link to it could mean either row.
  Rows that stay behind are not checked.

## 3. Command line

`bob task split` rewrites task lines across the vault, so it lives under
the `bob task` noun. Options are alphabetical and every long option has a
short alias.

```text
bob task split [OPTIONS] <TASK|NOTE> [-m TEXT | -n N]...
  -A, --agent-todos DIGEST     Confirm an #agent task that still has TODOs
  -d, --dry-run                Plan and print only; never locks, syncs, mints, creates, or writes
  -f, --format human|json      Default: human
  -m, --match TEXT             the splittable bullet containing TEXT; repeatable; unique or refuse
  -n, --nth N                  the Nth splittable bullet as listed; repeatable
  -o, --offline                Skip both sync cycles; commit locally
  -r, --retry-timeout SECONDS  Lock wait and re-plan budget
  -s, --section TITLE          split that section's bullets
      --bullet-ref LINE:DIGEST hidden stale-safe picker selector
```

A task locator is `note:block-id`, split on the last `:`; `[[note#^id]]`
is also accepted.

- **No selector** exits 2 with a numbered candidate list, for example:

```text
1  Ping Alice…
2  Write the rollback runbook (+1)
3  FUTURE WORK › Try logical replication
```

`-f json` emits the same candidates as `candidates[]`. A hidden
`--bullet-ref <line>:<digest>`, modelled on capture's hidden
`--task-ref`, gives pickers and agents a stale-safe selector. A stale
selector is refused (`split_stale_ref`) and never falls back to similar
text.

- **Shared shell** (extracted from `task_move/command.rs`): every verb takes
  the maintenance lock, pre-syncs (skipped by `-o`), runs the scan → plan →
  write-plan retry loop, makes guarded staged writes, makes one scoped git
  commit, and post-syncs. `--dry-run` skips the lock, sync, Git, and writes,
  and its plan equals the live plan. Exit 2 means usage and exit 1 means
  operational. The commit subject is `bob task split db#^upgrade (2 tasks)`.
- **TODOs in a new agent request.** A bullet that carries a live `#agent` tag
  keeps it, so its new task is a request. When that task has a
  [TODO](task-todos.md), split asks first: the real run writes and commits
  nothing and exits 1 with `agent_todo_confirmation_required` unless `-A`
  gives the digest of the dry run. A carried requirement asks with "Carry
  into an #agent task with 1 TODO?". A tagged subtask that only moves along
  with its bullet was a request already and never asks. While an agent
  signature resolves, `agent_request_refused` comes first and no digest gets
  past it.
- **JSON** uses schema 1, the same envelope as `bob task move`: `ok`,
  `dry_run`, `warnings`, `renamed_block_ids[]`, `repaired_files[]`, `git`,
  `applied_paths[]`, `deferred_paths[]`, `recovery_directory`, and
  `error{stage, code, message, hint}`.
  - **`renamed_block_ids[]`**: `{destination_path, old_block_id,
    new_block_id}` for each row that [took a new ID](#block-ids) in another
    note, as `bob task move` reports it. It is empty for a split inside one note.
  - **`candidates[]`**: `{ordinal, line, title, drawer, child_lines}`, plus
    `req{depth, mark, state, carriable}` on a requirement row. `mark` is the
    raw checkbox (`open`, `dropped`, `carried`, `legacy-met`, `unknown`),
    `state` the derived state from
    [Task requirements](task-requirements.md) §2, and `carriable` is false
    when selecting the row refuses. A req with a valid
    [birth minute](task-instants.md#requirement-readers) adds
    `req.created_at` (`YYYY-MM-DDTHH:MM`); the `title` never carries the
    field, and the human list prints it as a dim `+ {label}` after the
    title.
  - **`splits[]`**:
    - `owner{path, line, block_id, minted_id}`;
    - `tasks[{path, line, block_id, title, anchor_reused, child_lines}]`,
      plus `req_depth` on a carried requirement and, when descendant lines
      moved, `moves[{from, to}]`;
    - `stubs[{path, line, text}]`;
    - `placement{kind: below_owner|tasks_section|root_note|inbox, path}`.
  - **`agent_todo`**: present only when the split has TODOs to confirm, in a
    dry run or a refusal. See
    [Asking from a command](task-todos.md#confirm).
- **Human output.** Coloured with the capture styler. A dry run says
  _Would …_. Split output looks like this:

```text
✂ Split 2 notes into tasks · db.md
  ◯ Ping Alice about the cutover window   ^ping-alice-about · db.md:7
  ◯ Write the rollback runbook (+1)       ^write-rollback · db.md:9
```

Each [renamed ID](#block-ids) adds a line such as
`↻ ^bucket is now ^bucket-1 in projects/launch.md`.

The candidate list draws a requirement with the diamond (`◇` at every
depth — indentation alone shows depth), indented by depth, and marks a row
that refuses (`· dropped`, `· carried`, `· checked`, `· excluded`):

```text
1  ◇ Handles supported inputs (+3)
2    ◇ Handles Windows files · dropped (+1)
3  Morgan reported the original issue.
```

## 4. Obsidian gestures (summary)

Ctrl+Shift+T splits the bullet under the cursor, the counted bullets
(`N<Ctrl+Shift+T>`), or every splittable bullet a visual selection touches;
on a task line it opens a picker for all splittable notes, and on a drawer title
it opens the same picker scoped to that drawer. Nothing starts marked. `Tab`
marks or unmarks the highlighted row and advances; `Enter` splits marked rows,
or just the highlighted row if none are marked; `Esc` closes without writing.
Section bullets promote into that note's `## Tasks` intake and leave their live
link stub under the section.

On the link left under a task, press `Ctrl+Shift+T` again to open
**Bring back**. The desktop card previews [demoting](task-demote.md) the
linked task to that exact row. A `[>]` row becomes a requirement again,
and a plain link bullet becomes a note. Check the dropped fields, then
press `Enter` to confirm or `Esc` to keep the task. **Undo** covers all
the notes Bob changed. See the [keymap](reference/plugins/bob-navigation-hotkeys.md#bring-back).

Same-note splits are one editor transaction (one Ctrl+Z). A daily-note owner
routes new tasks to its `[root::]` note's `## Tasks` intake, or to the default
inbox when it has no root. Bob writes the destination first and guards each
file write against its planned preimage, rolling back a partial write when
possible. A cross-note split shows an **Undo split** notice action; it restores
the saved postimages only while every affected note still matches, and lists
the paths when edits make Undo unsafe. The cursor lands on the first new task,
and `Ctrl+O` returns to the source note; if Bob cannot open the destination, it
reports the destination path. Split never advances the review walk. The full
gesture contract and cursor landing are documented in this section and the
Obsidian keymap reference.

## 5. Canonical copy

The `contract` phase records this table here and in
[Merge tasks into a task, drawer, or section](task-merge.md). Rust, JS, and
the Mac app use these strings verbatim. Bob authors `message`/`detail`
fields, and clients render them.

| Key | Text |
| --- | --- |
| split notice | `✂ Split N note(s) into tasks · ◯ A… · ◯ B…`; `requirement(s)` when every pick is a requirement, `bullets` when notes and requirements mix. Each renamed ID then adds ` · ^old is now ^new` |
| split_managed_line | `Managed line — Bob writes it; split a note or drawer entry instead` |
| split_managed_line (answer) | `The answer stays with its question — split a note or drawer entry instead` |
| split_not_splittable (dropped) | `Dropped — restore it first` |
| split_not_splittable (carried) | `Carried — open the linked task` |
| split_not_splittable (checked) | `Checked box — split an unchecked note instead` |
| split_req_excluded (dropped ancestor) | `Its parent requirement was dropped — restore it first` |
| split_req_excluded (carried ancestor) | `Its parent requirement was carried into its own task — it goes with it` |
| split_duplicate_id | `Lines {a} and {b} both end in ^{id} — rename one first` |
| split_duplicate_id (another case) | `Lines {a} and {b} end in ^{ID} and ^{id}, the same ID to Obsidian — rename one first` |
| split_overlap | `“{ancestor}” already takes this branch — carry it alone and “{descendant}” goes with it` |

Glyphs: ↪ move, ⤵ merge, ✂ split, ⊘ cancelled, ⛓ dependency, ◌ removed
link, ↻ repair, and ⚠ warning.

## 6. SP vector index

`tests/fixtures/task_split/vectors.json` pins both planners byte-for-byte.
Each case carries `{id, title, input, expect}` where `input` holds
`{files, owner, selection, today, settings}` plus an optional
`now: "YYYY-MM-DDTHH:MM"`, the gesture's birth minute (absent means no
minute, so SP1–SP69 and SP76–SP93 are date-only), and `expect` holds either
`{ok: true, files, tasks, cursor, notice}` or `{ok: false, code, message}`.
A carried requirement's task adds `req_depth` and `moves`, and cases from
SP32 on also pin `stubs` and `placement`. `renamed_block_ids` holds the
renames of a case that has any; without it there are none.
bob-plugins copies the file byte-for-byte; bob-cli is authoritative.

| ID | Covers |
| --- | --- |
| SP1 | Cursor on a first-level authored note |
| SP2 | Cursor on a nested line (splits the owning first-level note) |
| SP3 | Cursor on a drawer entry (replaced inside its drawer) |
| SP4 | Count mode selects the first N splittable siblings |
| SP5 | Clamped count shows a notice and splits what exists |
| SP6 | A contiguous line selection splits every touched head line |
| SP7 | Non-contiguous `nth` picks split in document order |
| SP8 | `match` text selects the unique bullet, else refuses ambiguous or missing |
| SP9 | A trailing `^anchor` on the bullet becomes the task ID (no mint) |
| SP10 | P without an `^id` gains one silently in the same write |
| SP11 | `|` in the text becomes `/` in the stub alias |
| SP12 | `]]` and `[` / `]` in the text are dropped in the alias |
| SP13 | `#` in the text stays in the task title and alias |
| SP14 | Wikilinks and Markdown links flatten to display text in the alias; the mint uses the flattened words |
| SP15 | Emphasis (`**`, `__`, `==`, `~~`, backticks) is stripped in the alias only |
| SP16 | An 80+ character title truncates on a word boundary with `…` in the alias |
| SP17 | An uppercase child with notes remains ordinary content under the new task |
| SP18 | Tab-indented notes re-base to the destination indent unit |
| SP19 | Space-indented notes keep relative structure under a tab-indented parent |
| SP20 | A daily-note Event Task owner routes new tasks to P's `[root::]` note `## Tasks` |
| SP21 | A daily-note owner with no root routes to the inbox |
| SP22 | A section bullet routes to its own note's `## Tasks` intake |
| SP23 | `## Tasks` is appended when missing for section bullets |
| SP24 | Mentions disabled omits LINKED FROM and still converges under reconcile |
| SP25 | `#task` line refused as `split_already_task` |
| SP26 | Stub-only bullet refused as `split_stub` |
| SP27 | Managed Depends-On line refused as `split_managed_line` |
| SP28 | Pomodoro line refused as `split_managed_line` |
| SP29 | Checked checkbox refused as `split_not_splittable` |
| SP30 | Section-bullet selection kind routes without an owner mention |
| SP31 | Punctuated `WHAT IS SASE?` drawer entry splits inside its drawer |
| SP32 | A depth-1 requirement carries into its own task behind a `[>]` stub |
| SP33 | A leaf requirement's notes stay loose under the back-link |
| SP34 | The whole branch travels below P's block and its notes file under `NOTES` |
| SP35 | A depth-2 requirement carries with its own branch and leaves its siblings |
| SP36 | A depth-3 tab-indented requirement rebases to the new task |
| SP37 | A cursor on a requirement's note carries the innermost requirement |
| SP38 | A requirement's trailing `^anchor` becomes the task ID |
| SP39 | A daily-note owner carries into its `[root::]` note with a cross-note stub |
| SP40 | A dropped requirement is refused as `split_not_splittable` |
| SP41 | A carried `[>]` stub is refused as `split_not_splittable` |
| SP42 | A requirement under a dropped ancestor is refused as `split_req_excluded` |
| SP43 | An ancestor and its descendant picked together are refused as `split_overlap` |
| SP44 | Count walks requirement siblings under one parent only |
| SP45 | A note and a requirement split together keep their own stubs |
| SP46 | A flagged `[?]` requirement carries with its clean text |
| SP47 | A requirement under a done owner still carries |
| SP48 | A line selection inside a nested branch selects only the innermost requirement |
| SP49 | A line selection across a requirement and its descendant is an overlap |
| SP50 | A requirement's kept Cancel Log stays the new task's first child |
| SP51 | A note with children lands directly below P's block when more follows |
| SP52 | A bold note under a drawer remains splittable note content |
| SP53 | Managed REOPEN LOG refused as `split_managed_line` |
| SP54 | Gmail wire refused as `split_managed_line` |
| SP55 | Count splits notes and leaves the REOPEN LOG subtree and Gmail wire on the owner |
| SP56 | A stamped loose note drops the lead from the title, alias, and minted ID |
| SP57 | A stamped drawer entry with a trailing `^anchor` reuses that ID |
| SP58 | A signed lead is dropped the same way |
| SP59 | A stamped requirement carries with a clean title |
| SP60 | A stamped section bullet routes with a clean title |
| SP61 | A stamped note with children keeps those child bytes |
| SP62 | A note's `[created::]` field drops from the title, alias, and minted ID |
| SP63 | A spaced datetime `[created:: …T09:30]` drops the same way |
| SP64 | A `[created_at::]` companion drops with `[created::]`; children keep their fields |
| SP65 | A drawer entry drops a mid-text `[fresh::]` and a `[closed_at::]` and reuses its anchor |
| SP66 | An `^anchor` written before inline fields still becomes the task ID |
| SP67 | A bullet of only inline fields is refused as `split_not_splittable` |
| SP68 | A requirement's inline fields drop when it carries |
| SP69 | A section bullet's `[created::]` and `[by::]` fields drop as it routes |
| SP70 | `now`: a cursor split writes `[created_at:: now]` directly left of `[created:: today]` |
| SP71 | `now`: a count split stamps every new task with the same minute |
| SP72 | `now`: a carried requirement branch is born with the minute; the stub, NOTES, and moves are unchanged |
| SP73 | `now`: section bullets routed to `## Tasks` are born with the minute |
| SP74 | `now` on another day than `today` writes no companion |
| SP75 | A carried requirement's `[>]` stub keeps its valid `[created_at::]` birth minute, and its moved descendant reqs keep theirs |
| SP76 | A nested carried requirement's stub keeps its birth minute while its `^anchor` becomes the task ID |
| SP77 | An invalid requirement birth minute stays off both the stub and the new task |
| SP78 | The answer refused as `split_managed_line` |
| SP79 | A count split skips the answer and leaves it, with its details, on the original task |
| SP80 | A carried branch takes free names in the root note; links in it, in the owner's note, and in a third note follow |
| SP81 | Two notes are renamed because the root note uses their IDs in another case |
| SP82 | A minted ID leaves the name of a row that travels with it alone |
| SP83 | An owner without an `^id` mints one that is free in its own note |
| SP84 | A selected note whose ID is on another row is refused as `split_duplicate_id` |
| SP85 | A nested note whose ID repeats in another case is refused as `split_duplicate_id` |
| SP86 | A repeated ID is refused before it can enter another note |
| SP87 | An ID that repeats only inside a fence is no duplicate, and the cursor skips the fence |
| SP88 | A repeated ID on rows that stay does not stop a split |
| SP89 | An `^anchor` before inline fields is checked like any other |
| SP90 | An ID inside a fence of the root note is not in use there |
| SP91 | Managed AGENT LOG refused as `split_managed_line` |
| SP92 | A detail of an AGENT LOG entry refused as `split_not_splittable` |
| SP93 | Count splits notes and leaves the AGENT LOG subtree on the owner |
