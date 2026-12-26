# Merge tasks into a task, drawer, or section

Merging folds one or more source tasks into a destination-shaped container:
another task, one of its drawers, a section of a note, an album record, or a
notebook. The destination decides the shape: a bare area or project note holds
tasks, so `>` to one moves them (see
[Move open tasks between notes](task-move.md)); `>` to a task, drawer, or
section merges the sources into it.
[Records, notebooks, and prose notes](#notes) hold no tasks, so what lands there
is plain notes, from capture `>` and `bob task merge` alike.
Capture `<` merges sources into the task its own line creates (see
[Capture syntax](reference/capture-syntax.md#merge-in)). A
[reading task](#readings) sent to a section is linked there instead and stays
open. Split is the inverse: it turns notes back into tasks (see [Split bullets
out into tasks](task-split.md)). Merge labels committed through capture `~` / `~~`
or the Obsidian Links stage run this same engine (see [Task
relations](task-relations.md#21-merge-labels)). So does Obsidian's
[Send task to…](reference/plugins/send-task.md) (`Ctrl+Shift+M`), for every destination
except a move.

This file is the contract every implementation cites. The pure planner is
`plan_task_merge` in `src/native/task_merge/`; capture `>` transfer lines,
capture relation merges, and `bob task merge` all compose it, and the
Obsidian Links stage and Send task to… preview and commit through `bob task merge`
without reimplementing it. If an implementation disagrees with a vector, fix this
doc first in the same change.

## 1. The rule

For a direct task-owned `sase` fence, a task destination keeps T's recipe or
adopts one source recipe when T has none. Every other nonempty source recipe
must match it byte for byte. Drawer and section merges leave recipes on S and
omit them from copied prose.

T keeps its own [answer](task-anatomy.md#answer). When T is a question task with
none, it adopts the first one a source holds. Any other answer is copied as an
ordinary note. `bob task merge`, capture's `>` and `<`, and merge labels all
follow this. In a draft, T counts as the draft leaves it: a task that the same
draft creates as a question, or gives that type, is one.

> Merging S into a task T writes T first. S becomes one depth-1 req at the
> end of T's reqs zone, and S's authored children are **copied** beneath it.
> Merging S into a drawer or section keeps one plain title bullet in that
> container, with S's authored children copied beneath it.
> Copies carry no live anchors or live `[id::]` outside inline and fenced
> code; same-note links in the copy name S's note. Inline-code and
> fenced-code text is never touched, so literal `[id:: ...]`, `^id`, wiki
> links, and Markdown links inside code survive byte-for-byte, and a plain
> authored note containing `#task` is not a task row. Bob then re-points
> S's open dependents to T, prunes S's live links under today's open
> Pomodoros, and offers T in their place. S is written last: it is
> cancelled, carrying `🪢 LINKS: merged into [[T]]`, and keeps its original
> notes.

### Reading tasks are linked {#readings}

> Sending a reading task to a section writes one bullet there, holding the
> reading's own link to its reference. Nothing else changes: the task keeps
> its status, notes, dependents, and Pomodoro links.

Filing a reading next to a question should not end the reading, and
[reference sync](highlights-ref-sync.md) takes a cancelled reading task for an
abandoned reference. So whatever that sync reads as a reference's task is a
reading here:

- a `#ref` task whose first wikilink resolves to a note under `ref/`,
  including a book project's `^prj`;
- a legacy `^ref` tracker inside a reference note. Its own link names the PDF,
  so the bullet links the note, by path and title.

A task that only mentions a reference is an ordinary task. So is every reading
sent to a task or drawer, or into a new task with `<`: those merge and cancel
it as described below.

If a bullet in the section already links the reference, or one of its headings
or highlights, the outcome is `unchanged` and nothing is written. Two readings
of one reference on the same line share one bullet. One line can merge
ordinary tasks and link readings; the bullets land in typed order.

### Records, notebooks, and prose notes take plain notes {#notes}

> A task sent to a record, a notebook, or a prose section becomes a note there.
> The bullet has the shape that plain capture gives a note in that place, and
> every checkbox copied beneath it becomes a plain bullet. The source is
> cancelled as in any merge.

These notes hold facts and prose, never tasks. `bob records check` and
`bob notebooks check` report a checkbox in one, so a copied row loses its box by
the same test that they use:

| Copied row | Becomes |
| --- | --- |
| `- [ ] x`, `- [x] x`, any other status | `- x` |
| `- [-] x` | `- ~~x~~` |
| a finished `#task` row | its cleaned title, without fields |
| `1. [ ] x` | `1. x` |
| a req with `[created_at:: …]` | `- *YYYY-MM-DD HH:MM* — x` |
| a checkbox inside a code block | unchanged |

A `checkboxes_plain` info line reports how many rows changed. Area and project
sections and task drawers keep their checkboxes.

Vocabulary used below:

- **S** is a source task.
- **T** is the target task.
- **P** is the parent (owner) of the bullets being split (split docs only).
- A **container** is T itself, one of T's drawers, a section of a note, a
  record, which stands for its `## Notes`, or a notebook or one of its notes.

A bare area or project holds tasks, so `>` to one **moves** them (identity kept,
links repaired, no back-pointer). A task, a task's drawer, or a note's
section holds notes, so `>` to any of these **merges** the sources into it
(S's notes are copied, S retires as a cancelled tombstone that keeps them,
`🪢 LINKS: merged into [[T]]` on S, which T shows as _merged from_). Split
turns notes back into tasks (new tasks are born, live `[[#^id|Title]]` stubs
stay in the parent).

## 2. The fate of everything a merge touches

This table describes merged sources. A [linked reading](#readings) changes
nothing but the section.

| Thing | Fate |
| --- | --- |
| S's task line | `[-]` with `[cancelled:: today]` and the merge's `[closed_at::]` minute, the run's one clock (a Cancel Log provenance entry carries the same minute). `^id`, fields, and the creation date are kept, so every link to S still resolves. |
| S's description | Task T gets a direct requirement `- [ ] <description>`. Its [birth minute](task-instants.md#write-gate) matches S's `closed_at`. Bob omits the minute if T's valid `created_at` matches it or the same draft created T (`<`). A drawer or section gets a plain bullet `- <description>`. The copy has no link back to S. T's _merged from_ chip identifies the source. The copy and reported titles omit S's [agent link](agents.md#bind), which stays on S's cancelled line. |
| S's authored body (continuation paragraphs, tables, ordinary fences, and authored children) | Copied under the new requirement or title bullet with relative structure kept, including bytes before the first child and body text without a list wrapper. Under a task, S's reqs become depth-2 reqs, keep their bytes (a `created_at` they carry included, and none is added), and bold drawers remain notes; under a drawer or section the existing plain-title shape is kept. S keeps the originals. Copies strip only live `^id` anchors and live `[id::]` fields outside inline and fenced code; inline-code and fenced-code bytes (including literal `[id:: ...]`, `^id`, wiki links, and Markdown links) are preserved byte-for-byte, and ordinary non-task prose containing `#task` is never treated as a task row. Same-note block links in the copy (`[[#^x]]`, `(#^x)`) name S's note. Same-named drawers are **not** flattened into T's drawers. |
| S's direct `sase` recipe fence | Never copied as authored prose. Into a task, T keeps its recipe; when T has no nonempty recipe, the first source recipe is written in T's Zone 4 and every other nonempty source recipe must have identical payload bytes. A whitespace difference is a conflict. S retains its original fence on the cancelled tombstone. Into a drawer or section, the recipe stays only on S. Duplicate, unclosed, or ambiguously indented direct blocks refuse a task merge. Capture's signed-write guard refuses recipe adoption while an agent signer is active. |
| S's answer | T keeps its own answer. A question task with none adopts the first source's answer, details included, in T's answer zone instead of under the new requirement. Otherwise the answer is copied with S's body as an ordinary note: only its `🅰️ **ANSWER:**` marker goes. A drawer or section never adopts. S keeps the original. |
| S's open nested tasks | The merge is refused (`merge_source_open_subtasks`). |
| S's managed children: Depends-On, BLOCKS, LINKS, LINKED FROM, a Gmail wire, [Bob's warnings](task-anatomy.md#warnings), and the Schedule, Work, Rotten, and Cancel logs | Stay on S as history. An existing Cancel Log gets `*YYYY-MM-DD HH:MM* — 🪢 merged into [[T]]` prepended, as relation cancels do today. |
| Open tasks that depend on S (other than T) | The production dependency graph finds direct and inherited project dependents. Resolved Depends-On links to any source are replaced with T and deduplicated; unresolved or ambiguous links stay byte-for-byte and are reported, with their field IDs retained as breadcrumbs. When repointing joins a dependent and T, plain LINKS entries between them are removed in both directions in the same staged merge; labelled relations stay. A dependent without a block ID refuses the merge because it cannot be safely rewritten. BLOCKS mirrors follow the configured relation policy. A resulting cycle refuses the whole operation (`merge_dependency_cycle`). Re-pointing happens before the cancel, so cancel recovery never releases them. |
| T depending on S | Left in place. Cancel's existing recovery then treats it exactly as it would any cancelled prerequisite, which may recover T with `[unblocked::]`. |
| S's own open prerequisites | Not transferred. Reported in `prerequisites_left[]`, with a hint to add them by hand. |
| `starts after` successors pointing at S | Untouched. Reported in `successors_orphaned[]`, with a warning. |
| S's links under today's **open** Pomodoros | Pruned with cancel's rules (`task_cancel::prune`). |
| Closed sessions, other days, and mentions of S | Untouched. |
| T's status, schedule, priority, type, and freshness | Unchanged. T owns them. |
| T's LINKED FROM | Gains `[[S]] (merged into)`, which displays as _merged from_. T gains one req per source; the first-req scoop files T's loose notes into `Notes` (or the project note's `## Notes` section on a `^prj` task). |

## 3. Offers

When S lost at least one live link under today's open Pomodoros, T has no
live link in any of today's open Pomodoros, and T can hold one (open and not
Blocked), then **T is offered once**.

- The offer sits under the earliest open entry, in ledger order, that lost a
  source link. Its destination is the first removed source bullet's slot, so
  T takes S's place.
- The offer reuses group `hand_off` and adds an additive `merged_from`
  field (S's key) to the offer entry. Pickers, the Mac Pull-In card, and
  capture's `-p/--pull-in` therefore need no new group.
- A pick links T and applies the existing pick semantics: it raises T to Next
  and stamps it fresh. Bob never auto-links.

## 4. Containers and the strict section resolver

A recurring task cannot be the source (`merge_source_recurring`) or
the destination task (`merge_target_recurring`). To keep material with
one [occurrence](recurring-tasks.md#done-planning), target its Notes drawer.
A different named drawer moves to the next occurrence.

- **Task:** `task_block_layout::insert_reqs` appends each source as a depth-1
  req at the end of T's reqs zone. If T had no reqs, the first-req scoop
  moves loose notes to `Notes` (or `## Notes` for a `^prj` task).
- **Drawer:** `resolve_drawer_for_write` (or `resolve_h2_for_write` on
  `^prj`). Insert at `drawer_insertion` / `h2_insert_position`. A missing
  drawer is created through the shared ensure helper.
- **Section (`@c#section`, `bob task merge -s`):**
  - The candidates are the note's eligible non-structural H2s. `## Tasks`,
    status-group headings, and reserved headings are never sections.
  - An exact-key or slug match selects that H2.
  - A strict prefix, or a slug at edit distance 1, of an existing heading is
    refused (`merge_section_near_duplicate`, copy "did you mean
    ## Future Work?").
  - Otherwise `## Title Case` is appended at the end of the note.
  - The bullet goes where `@c#section` capture puts one: after the last
    top-level bullet above the next heading of any level, so a subheading and
    what it holds stay below it. A section with no such bullet takes it right
    under the heading. Markdown reads text on the line below a bullet as part of
    that bullet, so the new bullet goes below such text, and a blank line keeps
    it apart from text or a table on the line below the heading.
  - This is deliberately stricter than `@c#Prefix` section bullets, which
    accept a prefix, match eligible headings at any level in any note, and
    [create a missing section](capture.md#creating-a-missing-section).
    An area or project merge needs an eligible H2.
- **Record (`-i album/record`, with or without `-s`):**
  - The section is found as a [`- #section` group](records.md#capture) in a
    record capture finds it, with the same refusals for a near miss, a tie,
    and a section that Bob writes. A missing section is created, titled as
    capture titles it.
  - With no section, the container is `## Notes`. A missing one goes where
    capture puts it, before the record's other sections. `-s notes` names the
    same place, except when the record has its own lowercase `## notes`.
  - In `## Notes`, the title bullet is dated, and signed by an agent, when the
    album has [`dated_notes`](records.md). Other sections take a bare bullet.
  - The album's records index is staged in the same write, as a plain record
    capture stages it.
  - The record must exist. An address under an album never falls back to
    another note with that name.
- **Prose section (`-i note -s section`):** the section is found, created, and
  refused as `@note#section` does it, at any heading level. The title bullet is
  plain, with no `[created::…]`.
- **Notebook (`-i notebook`, with or without `-s`, or `-i notebook:id`):**
  - The place is the one [plain capture](notebooks.md#capture) writes to. With
    no section, the note goes after the last note above the first `##`. With
    `-s`, it goes after the last note of that section, which is created at the
    end of the notebook when it is missing.
  - Both take a bullet that ends in `[created::YYYY-MM-DD]`, with a blank line
    between notes.
  - `notebook:id` names a note, because a notebook has no tasks to name. The
    title bullet goes beneath that note, after what it already holds, and
    carries no stamp.
- **Quotes mean exact, in every note.** `#"ideas for iOS"` in capture and
  `-s '"ideas for iOS"'` on the command line name that title: an existing
  heading matches in any case, and a missing one is created exactly as quoted,
  even next to a near miss. Without quotes the text can be a slug, and a missing
  section is created in Title Case (`## Ideas For Ios` in an area).
- **Section provenance:**
  - Sections have no task endpoint, so S gets a Cancel Log entry
    `*YYYY-MM-DD HH:MM* — 📥 merged into [[c#Section]]` instead of a relation.
    The link names the heading that the merge wrote to, so a bare record gives
    `[[album/record#Notes]]`. A notebook gives `[[lab]]` at its top level and
    `[[lab#^id]]` beneath a note.
  - The cancel comes before that entry, and in the same write S leaves today's
    open Pomodoros, as in a task merge. Nothing is offered in its place.
  - A section merge is refused when S has open dependents
    (`merge_section_has_dependents`), because there is no task for them to
    wait on.
  - Typing `@proj+prj#section` instead gives a relation-bearing merge into
    `^prj`'s H2 drawer.
- **Payload shape:**
  - For a task container, each source block starts with `- [ ] <description>`
    at relative indentation zero; the req writer adds T's child indentation.
    S's children sit one level below the new req, and its reqs become
    depth-2 reqs. Drawer and section containers keep the plain title bullet
    at the container's child indentation, with children one level below it.
  - Relative indentation is preserved. When the two notes use different
    indent units, leading list indentation is converted unit for unit.
    Fenced-code content is only re-based. In a record, notebook, or prose note,
    a code block's own indent is converted with the note that holds it, so it
    stays inside that note.
  - Records nest with two spaces. Notebooks and prose use the note's own indent
    unit, or a tab.
  - With several sources, each one is a separate group, in typed order,
    appended after the container's existing entries.

### Sources without a block ID {#no-id}

A merge into a task or its drawer links back to its source, so that source needs
a block ID. A merge into a note leaves no such link. There `bob task merge` also
takes a source by its stable key, the one that [`bob agents`](agents.md) reports:

- `note@hex8`, where `hex8` is the start of the SHA-256 of the task's text
  without `#task`, fields, or a block ID;
- `note@hex8~N` for the Nth task without an ID in that note with the same text.

The merge writes what it would write for a source with an ID, and the source
still has no ID afterwards. Four rules keep a key from naming the wrong task:

- A key whose text no longer matches is refused (`task_not_found`).
- A task that has a block ID is never named by a key.
- The same command again is `unchanged`, or refused, and never files twice.
- Cancelling one of two equal tasks can pass its key to the other. So when a
  cancelled task with the same text, in the same note, was already merged into
  this place, an open one is refused (`merge_source_twin_filed`). Give it a block
  ID to merge it there too.

Capture `>` and `<` take block IDs only.

## 5. Refusals

Every refusal refuses the whole operation, before any write. Refusals that
protect a source from being cancelled do not apply to a
[linked reading](#readings): it may be closed, recurring, a book with open
chapters, or hold open subtasks, and open tasks may depend on it. The codes
are:

| Code | Refused when |
| --- | --- |
| `merge_source_closed` | S is closed, unless it is already merged into this same T (see §6) |
| `merge_source_needs_id` | S is named by its [stable key](#no-id) and the destination is a task or a drawer |
| `merge_source_twin_filed` | S is named by its stable key, and an equal task in its note is already merged into this place |
| `merge_source_recurring` | S is a recurring task |
| `merge_target_recurring` | T is a recurring task; merge into its Notes drawer instead so the source does not recur forever |
| `merge_project_open_work` | S is an open `^prj` whose project still has open resident tasks or open direct sub-projects; cancel the project first (it takes its work with it) or move its tasks out |
| `merge_source_open_subtasks` | S has open nested tasks |
| `req_depth` | S's req chain plus its new head would exceed `MAX_REQ_DEPTH` (16) |
| `merge_target_closed` | T is closed |
| `merge_target_is_source` | T is one of the sources |
| `merge_target_inside_source` | T is nested under S |
| `merge_dependency_cycle` | re-pointing a dependent would create a cycle |
| `merge_section_has_dependents` | a section merge's S has open dependents |
| `merge_section_near_duplicate` | the section name nearly matches an existing heading |
| `merge_section_reserved` | the section name is reserved, structural, or blank |
| `merge_into_note_without_section` | an area or project is named with no section |
| `prose_holds_no_tasks` | a prose note is named with no section |
| `album_holds_no_tasks` | an album is named instead of one of its records |
| `record_not_found` | the album has no such record; the message offers the nearest one |
| `merge_creates_no_record` | the address is `album/^new` |
| `merge_note_unsupported` | the note takes no merge: a reference, daily, bank, mail, archive, track, root, or untyped note |
| `notebook_holds_no_tasks` | S is an open `#task` inside a notebook, where its cancelled line could not stay; move it out first |
| `notebook_parent_not_found` | `notebook:id` names no note bullet; the message offers the nearest ID |
| `notebook_section_near_miss`, `notebook_section_ambiguous` | the section refusals of plain capture into a notebook |
| `record_section_near_miss`, `record_section_ambiguous`, `section_near_miss`, `section_reserved` | the section refusals of plain capture into a record or prose note |
| `album_schema_invalid` | the record's album has a broken `record:` schema |
| `merge_sase_block_invalid` | A task destination or an open source participating in a task-destination merge has duplicate, unclosed, extra-info, or ambiguously indented direct SASE recipe ownership |
| `merge_sase_block_conflict` | A task destination and its open sources contain different SASE recipes (machine and payload); make both identical or clear one |
| `duplicate_answer` | T would adopt an answer from a source that holds two; remove one first |
| `ambiguous_drawer`, `reserved_drawer`, `drawer_near_duplicate` | the existing drawer-resolver codes |

A destination that takes no merge is refused before the sources are read.

S **may** be nested (its tombstone stays in place) and may live in the same
note as T.

## 6. Idempotency and the gesture variants

- **Re-runs.** When S is cancelled and its LINKS line already holds this
  merge label to this T (or, for a section, its Cancel Log already holds
  this entry), that source's outcome is `unchanged`. It costs zero writes
  and exits 0. A whole-`unchanged` run makes no commit. A retry resolves the
  destination as the first run did, so a bare record and its `-s notes` count
  as one place, and so do a section's slug and its title. The report names the
  heading or drawer as the note has it, not as it was typed. A source named by its
  [stable key](#no-id) follows the same rule.
- **Linked readings.** A reading is `unchanged` when the section already links
  its reference. A reading that an earlier Bob cancelled into the same section
  stays `unchanged` too, by its Cancel Log.
- **Label gestures** (capture `~` / `~~` and the Links stage with a
  configured merge label) with an already-closed S write the relation only,
  with outcome `already_closed`. The explicit forms (`>`, `bob task merge`)
  refuse instead.
- **Reconcile.** `merge` followed by `bob task reconcile` must be a no-op.

## 7. Write order

1. T's note.
2. The album note, when T is a record whose index changes.
3. Dependents' notes.
4. Other link-repaired notes.
5. The daily note.
6. S's notes, last.

A failure after T leaves S open and intact: a visible duplicate, never a
loss. Capture inherits this order from `CaptureBatchPlanner`'s
destination-before-source staging. The CLI inherits it from the task-move
write-plan ranking.

## 8. Merge labels (summary)

Configurable merge labels live in `relations.merge_labels` (default `[]`;
the `>`, `<`, and `bob task merge` gestures always write
the first configured label, falling back to `merged into`). Committing a merge label through
capture `~` / `~~` or the Links stage merges the source into the target at
commit time. The one-effect-per-label overlap rule spans all four lists;
a key in more than one list is dropped from all of them with a warning.
The full contract, gestures, verdicts (`merged`, `already_closed`,
`new_task`, `conflict`), equivalences, and copy live in
[Task relations §21](task-relations.md#21-merge-labels).

## 9. Command line

`bob task merge` rewrites task lines across the vault, so it lives under
the `bob task` noun. Options are alphabetical and every long option has a
short alias.

```text
bob task merge [OPTIONS] -i <TASK|NOTE> [-D TITLE | -s TITLE] <TASK>...
  -D, --drawer TITLE           T's drawer, exact title; created if missing (^prj: H2, Title Case)
  -d, --dry-run                Plan and print only; never locks, syncs, mints, creates, or writes
  -f, --format human|json      Default: human
  -i, --into TASK|NOTE         a task, a record, a notebook or its note:id, or another note with -s
  -o, --offline                Skip both sync cycles; commit locally
  -p, --pull-in PICKS          all, none, or offer numbers/keys — same parser as capture
  -r, --retry-timeout SECONDS  Lock wait and re-plan budget
  -s, --section TITLE          a section of the note, created if missing; '"Title"' is exact
```

Each source is `note:block-id`, `[[note#^block-id]]`, or, for a task
[without an ID](#no-id), `note@hex8[~N]`.

```text
bob task merge -i question/disk_life inbox:watch-disk    # its ## Notes
bob task merge -i question/disk_life -s Evidence inbox:watch-disk
bob task merge -i lab inbox:try-ligase                   # a top-level note
bob task merge -i lab:cloning inbox:try-ligase           # beneath ^cloning
bob task merge -i essay -s Ideas inbox:drafts
bob task merge -i dev -s Ideas inbox@4f1c09ab            # a task with no ID
```

- **Teaching misuse.**
  - `merge -i dev` without `-s` is refused (`merge_into_note_without_section`)
    with "a note holds tasks; use `bob task move -t dev`, or name a section
    with -s".
  - `merge -i essay` without `-s` is refused (`prose_holds_no_tasks`) with "a
    prose note holds no tasks; name a section: @essay#…".
  - `move -t dev:upgrade` is refused (`move_to_task`) with "to fold tasks
    into dev:upgrade, use `bob task merge -i dev:upgrade …`".
- **Shared shell:** every verb takes the maintenance lock, pre-syncs (skipped
  by `-o`), runs the scan → plan → write-plan retry loop, makes guarded
  staged writes (destination first, source last), makes one scoped git
  commit, and post-syncs. `--dry-run` skips the lock, sync, Git, and writes,
  and its plan equals the live plan. Exit 2 means usage and exit 1 means
  operational. The commit subject is
  `bob task merge -> db#^upgrade (2 tasks)`, or
  `bob task merge -> dev#Notes (1 task, 1 reading)` with a linked reading.
- **JSON** uses schema 1, the same envelope as `bob task move`: `ok`,
  `dry_run`, `warnings`, `repaired_files[]`, `git`, `applied_paths[]`,
  `deferred_paths[]`, `recovery_directory`, and
  `error{stage, code, message, hint}`. Merge records, targets, sources, and
  offers use snake_case field names; absent optional fields are omitted.
  - **`merges[]`** (`MergeRecord`, shared with capture):
    - `source{path, block_id?, key?, line, title}`; `line` is where the source was
      before the merge. A source named by its [stable key](#no-id) has `key`, in
      full (`inbox.md@4f1c09ab`), and no `block_id`. Every other source has
      `block_id` and no `key`;
    - `target{path, block_id?, title?, drawer?, section?, kind, note_kind?, line?, created, status_symbol?, status_name?}`;
      `line` is the 1-based post-merge line, after Bob has settled the note
      (`bob task merge` only; capture reports it before settling), `created` is
      true when the merge created the drawer or section, or when the container is a
      task created by this item or an earlier item of the same draft (so the two-item `>`
      equivalent reports it too), and
      `status_symbol`/`status_name` report the target's final status for
      `task` and `drawer` kinds. For a [note without tasks](#notes),
      `note_kind` is `record`, `notebook`, or `prose`, and `title` is the
      note's title with its emoji (`📓 Lab`). Its `kind` is `section`, with
      `section` the heading as written (`Notes` for a bare record). A notebook
      also has the kinds `notebook`, its top level, with no `section` or
      `line`; and `note_bullet`, with the `block_id` and `line` of the note
      that holds the new one. Sections of areas and projects omit `note_kind`
      and `title`;
    - `label`, `outcome` (`merged`, `linked`, `unchanged`, or `already_closed`),
      `previous_status`, `previous_status_name`, `status_symbol`, `status_name`
      (the source's status after the merge: `-`, Cancelled, using the vault's names).
      `linked` is a [reading](#readings) that got its bullet; its two statuses
      are equal;
    - `moved_lines`, `moved_notes` (copied line and note counts; field names stay);
    - `dependents_repointed[]`, `prerequisites_left[]`,
      `successors_orphaned[]`, and `absorbed_plain_links[]` (the same
      `{path, line, source, target, dependency}` row shape as reconcile;
      each removed LINKS entry is attributed to its authored source and
      reports which endpoint waits on the other);
    - `links_pruned`, `consequences[]` (`{kind, tone, text, keys}` with titled
      Bob-authored sentences, never keys), `offers[]`. The kind `notes_kept`
      says that a linked reading's own notes stay with its task, and
      `checkboxes_plain` counts the rows that lost their boxes;
    - `message` (Bob-authored, byte-identical);
    - `landing{path, line, text}`, from `bob task merge` only: the bullet that this
      merge wrote for the source, in the note as Bob settles it. `text` is that
      whole line, indent included. Omitted when it wrote none;
    - `retired{path, line}`, from `bob task merge` only: where the cancelled source
      is in its settled note. Omitted for a source that this merge did not cancel,
      such as a linked reading or one that was already merged.
  - The top level adds `pull_in` (capture's shape) and three fields for a client
    that shows, applies, and undoes a merge:
    - `planned_paths[]`: every file the run writes, in write order, on dry and live
      runs. It is empty when there is nothing to write or the merge is refused;
    - `write_images[]`: `{path, before_sha256, after_sha256}` for each of those
      files, in the shape that
      [`bob task relate`](task-relations.md#md9-bob-task-relate) uses. The hashes
      are lowercase SHA-256 of the whole file, and `null` for a missing file;
    - `summary`: one sentence for the whole merge, for every destination
      ([wording](#10-canonical-copy)). Omitted when the merge is refused, or when
      a live run could not write all of it. A failed commit or sync keeps it,
      because the notes are written.
- **Human output.** Coloured with the capture styler. A dry run says
  _Would …_. Merge output looks like this:

```text
⤵ Merged 1 task into “Upgrade Postgres to 17” · db.md › FUTURE WORK
  ⊘ Benchmark logical replication   inbox.md:1 · Next → Cancelled · 2 notes copied
  ⛓ Cut over prod                   now waits on “Upgrade Postgres to 17”
  ◌ BUILD link removed              offer 1: link “Upgrade Postgres to 17” under BUILD (-p 1)
  ↻ repaired 1 link in 1 note
git  committed 1a2b3c4 · synced
```

A linked reading looks like this:

```text
⤵ Linked 1 reading in “Notes” · dev.md › Notes
  🔗 How long until the root disk fails?   inbox.md:7 · stays Ready
  ℹ 2 notes stay with “How long until the root disk fails?”
```

A record, notebook, or prose note is named by its title, then the place and
path (`📓 Lab › Ideas  lab.md`, `📓 Lab › ^cloning  lab.md`, or `📓 Lab  lab.md`):

```text
⤵ Merged 1 task into ❓ How long will the disk last? › Notes  question/disk_life.md
  ⊘ Watch the disk   inbox.md:7 · Next → Cancelled · 2 notes copied
  ℹ 1 checkbox becomes a plain bullet
```

When a live run leaves offers unpicked, it prints one hint naming the
capture that links T later (`bob capture '@db:upgrade'`).

## 10. Canonical copy

The `contract` phase records this table here and in
[Split bullets out into tasks](task-split.md). Rust, JS, and the Mac app
use these strings verbatim. Bob authors `message`/`detail` fields, and
clients render them.

| Key | Text |
| --- | --- |
| merge header | `⤵ Merged N task(s) into “T” · c.md[ › CONTAINER]` / `Would merge …` |
| merge header (new target) | `⤵ Merged N tasks into new “T” · c.md` / `⤵ Would merge N tasks into new “T” · c.md` |
| source row | `⊘ S  path:line · Prev → Cancelled · N notes copied` (or `· title only`; singular `1 note copied`) |
| link header | `⤵ Linked N reading(s) in “T” · c.md › CONTAINER` / `Would link …`; with tasks on the same line, `Merged N task(s) and linked N reading(s) into …`; with nothing to write, `Already linked in …` |
| reading row | `🔗 S  path:line · stays Status` |
| reading `message`, unchanged | `Already linked in “T”` |
| merge or link header (record, notebook, prose) | `⤵ Merged N task(s) into EMOJI TITLE › SECTION  path.md`, with the same verbs as the rows above; a notebook shows `› ^id` for a note and nothing for its top level |
| plain bullets row | `ℹ N checkboxes become plain bullets` (singular `1 checkbox becomes a plain bullet`) |
| kept notes row | `ℹ N notes stay with “S”` (singular `1 note stays`) |
| dependent row | `⛓ “D” now waits on “T”` (from `consequences[]`, titles never keys) |
| prune/offer row | `◌ ENTRY link removed  offer N: link “T” under ENTRY` |
| link leaves row | `“S” leaves ENTRY` (one per open Pomodoro entry that lost S's link) |
| link leaves aggregate | `“S” leaves N of today's Pomodoros` (when entries cannot be named) |
| prerequisite warning | `⚠ “S” waited on “P”; “T” does not · add &note:id` (names every prerequisite with titles; hint uses the real locator) |
| successor warning | `⚠ N task(s) start after “S”; they won't be offered when “T” finishes · relink with ~` |
| merge-only Pull-In (one) | `Link “T” in place of “S”` (capsule `Pull in`, glyph `hand_off`) |
| merge-only Pull-In (many) | `Link “T” in place of N merged tasks` |
| repair row | `↻ repaired N link(s) in M note(s)` |
| section Cancel Log | `📥 merged into [[c#Section]]`, or `[[c]]` and `[[c#^id]]` in a notebook |
| merge_section_has_dependents | `“D” waits on ^s; merge into a task (@c+id) so it can wait there` |
| merge_source_open_subtasks | `“S” has N open subtasks; move or close ^sub first` |
| merge_dependency_cycle | `“D” would wait on “T”, which already waits on it` |
| merge_target_inside_source | `^t is nested under ^s; merge ^s elsewhere or move ^t out first` |
| merge_source_closed | `“S” is already merged into “T” (foo.md)` (names the existing merge target) |
| merge_in_needs_new_task | `“< merges into the task this line creates”` plus the context-table copy |
| merge_in_extra_text | `“everything about the new task goes before <; only @note+id tasks follow it”` |
| merge_in_arrow_spacing | `“put spaces around <: New task < @a+x”` |
| incomplete_merge_in | `“pick tasks to merge in after <, or write \< to keep it”` |
| merge_in_source_also_marked | `“S merges into the new task; it can't also be its prerequisite / dependent / relation”` |
| shell_ate_merge_in_arrow | `your shell ate “<”: quote the draft (bob capture 'New task < @a+x')` |
| transfer_extra_text | `a > line takes one destination and nothing else; put notes in a separate @c+id item` |
| transfer_source_suffix | `sources are whole tasks; drop #drawer from @a+x` |
| incomplete_transfer_record | `transfer destination needs a record: @album/<record>` |
| transfer_destination_album | `question is an album; pick a record: @question/…` |
| transfer_destination_record | `> adds to an existing record; create it first, then merge` (`@album/^new`), or what else the address names |
| transfer_destination_prose | `a prose note holds no tasks; name a section: @essay#…` |
| transfer_destination_notebook | `lab is a notebook, and its notes have no drawers; name the note or a section: @lab+… or @lab#…` |
| `transfer_copy` | `Merge N task(s) into PLACE`, `Link N reading(s) in PLACE`, or both on one line; `Merged` and `Linked` after the write; `Already merged into PLACE`. PLACE is `EMOJI TITLE › SECTION`, or `note › SECTION` for a reading in an area or project |
| `summary` | The same sentences for every destination: `Merge …` on a dry run, `Merged …` after the write, and `Already merged into PLACE` when nothing was left to do. A source that was already there is not counted. PLACE is also `“T”` for a task, `“T” › DRAWER` for its drawer, and `note › SECTION` for a section of an area or project |
| transfer_arrow_spacing | `put spaces around >: @a+x > @c` |
| shell_ate_transfer_arrow | `your shell ate “>”: quote the draft (bob capture '@a+x > @c') and delete the empty file “@c”` |
| nav merge strip | `⤵ Merges “S” into “T” · copies N notes · cancels “S” · N dependent(s) now wait on “T” · offers “T” under ENTRY` |
| nav mobile | `⤵ merging needs the desktop app` |

Glyphs: ↪ move, ⤵ merge, 🔗 linked reading, ✂ split, ⊘ cancelled, ⛓ dependency, ◌ removed
link, ↻ repair, and ⚠ warning.

## 11. Reliability guarantees and invariants

Markdown files cannot give crash-atomic multi-file transactions. What is
promised instead:

- each operation is validated as one plan;
- writes are guarded, run in copy-then-retire order, and leave recoverable
  partial failures;
- outcomes are reported as `applied`, `unchanged`, `stale`, or `partial`
  with paths;
- every input is revalidated at commit, including the dependency graph's
  read set.

Property tests (Rust) must hold for merge, split, and many-source move:

1. Every block link that resolved before still resolves to the same block as
   before.
2. `bob task reconcile` is a no-op afterwards: mirrors, BLOCKS, fields,
   and LINKED FROM all converge, and no repointed pair is left holding a
   plain link beside its dependency for the
   [plain-link fold](task-relations.md#22-plain-links-and-dependencies) to
   drop (MG21).
3. A dry run equals the result except for `dry_run`.
4. A re-run is `unchanged`, with zero writes.
5. A merge never produces a transient unblock of a re-pointed dependent.

## 12. MG vector index

Each MG row names the preimage, the gesture, and the byte-exact postimage
expectation. The implementation tests live in
`src/native/task_merge/tests.rs` and the files in `src/native/task_merge/tests/`.

| ID | Covers | Preimage → gesture → postimage |
| --- | --- | --- |
| MG1 | Title-only S into T | S with no children becomes one depth-1 req under T; S retires with `merged into` |
| MG2 | Nested drawers travel | S's req and nested drawers copy under the new req without flattening; the originals stay on S |
| MG3 | Anchors linked from a daily note | A daily-note link to an anchor under S is byte-unchanged and still resolves to S. The copy has no `^` anchors, and there is no collision rename, including when S and T share a note (MI4) |
| MG4 | Authored body | Continuation prose before children, wrapper-free tables and fences, and authored children travel; direct managed logs stay on S |
| MG5 | Re-point dependents | The production graph finds direct and inherited project dependents; resolved links re-point, unresolved links and field breadcrumbs remain, and ID-less dependents refuse |
| MG6 | T depends on S | Left in place; cancel recovery may recover T with `[unblocked::]` |
| MG7 | Dependency cycle | Re-pointing that would create a cycle refuses the whole operation (`merge_dependency_cycle`) |
| MG8 | Successor warning | Configured `starts after` successors of S are untouched and reported in `successors_orphaned[]`; labels outside the supplied policy are ignored |
| MG9 | No transient unblock | Re-pointing lands before the cancel, so cancel recovery never releases a re-pointed dependent |
| MG10 | T already linked | No offer when T already has a live link under today's open Pomodoros |
| MG11 | T Blocked | No offer when T cannot hold one; the prune still lands |
| MG12 | Offer placed | T with no live link is offered once under the earliest open entry that lost a source link, at the first removed bullet's rebased slot after edits, with `merged_from` |
| MG13 | Section dependents refusal | A section merge whose S has open dependents is refused (`merge_section_has_dependents`) |
| MG14 | Section near-duplicate refusal | A section name at strict prefix or slug edit distance 1 is refused (`merge_section_near_duplicate`) |
| MG15 | Section Title Case creation | A missing section is appended as `## Title Case`; `#"Exact Title"` forces exact text |
| MG16 | Re-run unchanged | A merged S re-run against the same T is `unchanged` with zero writes and no commit |
| MG17 | Reconcile no-op | `merge` followed by `bob task reconcile` changes nothing |
| MG18 | Nightly archive | A tombstone archived by `bob task archive` keeps T's _merged from_ entry rewritten to the `done/` path |
| MG19 | Label in two effect lists | A key in `merge_labels` and any of `cancel_labels`, `complete_labels`, or `successor_labels` has no effect and is dropped from all lists with one warning |
| MG20 | Payload order | Several sources land as reqs in typed order after T's existing reqs; loose notes are filed in Notes |
| MG21 | Tie absorption after repoint | Plain LINKS entries between a repointed dependent and T disappear in both directions and reconcile is a no-op |
| MG22 | First-req scoop | A new req follows managed links; loose notes move to Notes before logs, leaving no tidy work |
| MG23 | Existing reqs and Notes | New req follows the last existing req subtree; the existing Notes drawer stays untouched |
| MG24 | Project task target | A `^prj` req lands under the project task and loose notes move to `## Notes` |
| MG25 | Nested req depth | Source reqs become depth-2 reqs; adding a head beyond depth 16 refuses `req_depth` before writes |
| MG26 | Drawer and section containers | Both retain the plain title-bullet bytes |
| MG27 | SASE recipe ownership | A task target keeps its recipe or adopts one identical source recipe in Zone 4; source recipes stay on tombstones and never enter copied req prose |
| MG28 | SASE recipe conflicts | Distinct payload bytes, duplicate direct blocks, and unclosed direct blocks refuse before writes |
| MG29 | Non-task SASE history | Drawer and section merges leave each source recipe on its tombstone and out of destination prose |
| MG30 | Answer adopted | A question task with no answer gets the source's answer and details after its Cancel Log, with links repaired and anchors stripped; it is not copied under the req and counts as no moved note |
| MG31 | Answer kept | A question task's own answer stays; the source's becomes a note under the req |
| MG32 | Answer as a note | A task that is not a question, a drawer, and a section each get the answer as an ordinary note |
| MG33 | Two source answers | Adopting refuses `duplicate_answer` before writes; a merge that copies notes takes both |
| MG34 | Several answered sources | The first in typed order is adopted; the rest become notes |
| MG35 | Reading into a section | One bullet holding the reading's own link, in an existing or created section; the task, its Pomodoro link, and every other note keep their bytes; a re-run is `unchanged` |
| MG36 | Refusals a reading skips | A reading that is closed, recurring, a book with open chapters, waited on, or holding an open subtask is still linked, and dependents are not repointed |
| MG37 | Already linked | A bullet at any depth in the section counts, including a link to a heading or highlight; prose, code, and other sections do not |
| MG38 | Mixed line | Tasks merge and readings link in typed order; two readings of one reference share a bullet; kept notes are reported |
| MG39 | What a reading is | A legacy `^ref` tracker is linked by path and title; a task that only mentions a reference, or whose reference is missing, merges |
| MG40 | Readings elsewhere | Task and drawer targets merge and cancel a reading; a reading already merged into the section by an earlier Bob stays `unchanged` |
| MG41 | Bare record | The title bullet lands in `## Notes`, created before other sections when missing, with children nested by two spaces; dated and signed only when the album dates notes; the target reports `note_kind` and `title` |
| MG42 | Record section | A bare bullet in the section that capture would pick or create; `-s notes` equals the bare record; near misses, ties, and blank titles refuse |
| MG43 | Prose section | A plain bullet in an existing section at any level or a created one; line endings are kept |
| MG44 | Checkboxes | Every form becomes a plain bullet in records, notebooks, and prose, code blocks keep their bytes and stay inside their note, and one info line counts the rows; an area section keeps its boxes |
| MG45 | Notes that take no merge | Albums, `^new`, missing records, bare prose, bare areas, and unsupported types each refuse with their own message and code |
| MG46 | Retry by another name | Provenance names the written heading; a retry by path, stem, alias, slug, or title is `unchanged` with zero writes |
| MG47 | Reading into a note without tasks | One bullet with the reading's link, dated in a dated `## Notes` and stamped in a notebook; the task stays open; a re-run is `unchanged` |
| MG48 | Album index | The index is written after the record and before the source, and left alone when it is current |
| MG49 | Several sources into a note | Bullets land in typed order, each with its own children and count |
| MG50 | Notebook top level and section | A `[created::…]` bullet after the last note of the region, in an existing or created section; a YAML list in the frontmatter is not a note; line endings are kept; near misses, ties, and blank titles refuse |
| MG51 | Beneath a notebook note | An unstamped bullet one level below the note, after what it holds; `note:id` is a task in every other note; a missing ID or a task as the parent refuses |
| MG52 | Notebook target report | `kind`, `section`, `block_id`, and `line` for each place, with `note_kind` and `title` |
| MG53 | Several sources into a notebook | Blank lines separate them at the top level and in a created section; beneath a note they follow one another |
| MG54 | Source in a notebook | A stray `#task` refuses `notebook_holds_no_tasks`, and a note bullet is `not_a_task` |
| MG55 | Capture `>` into a note | Each destination writes what `bob task merge` writes, alone and in a draft whose earlier item changed the same note; the dry run equals the capture, and a re-run is `unchanged` |
| MG56 | Capture `>` refusals | Both parsers and the capture give one message and code, before any write; a missing source is reported first |
| MG57 | Source linked in Today | A section, notebook, record, or prose merge removes the source's links under today's open Pomodoros in the same write, reports `links_pruned`, and offers nothing; `bob task reconcile` then changes no file. Capture `>` does the same |
| MG58 | Quoted section | `-s '"Title"'` creates that spelling in every note type, near miss or not; without quotes a missing section is Title Case |
| MG59 | Section with a subheading | The bullet lands where a capture into the same section puts one: above the first subheading, after the last top-level bullet, or right under a heading with none |
| MG60 | Repeat's report | A re-run names the section or drawer as the note spells it, for tasks and readings |
| MG61 | Configured label | `bob task merge` writes the first of `relations.merge_labels` on S and T, and a re-run is `unchanged` |
| MG62 | Source without an ID | Named by its stable key, it leaves in every note what the same source with an ID leaves, minus that ID; the report has `key` instead of `block_id`; no temporary ID shows in a note, report, or commit; a re-run is `unchanged` |
| MG63 | Equal sources without IDs | Each key files one task, a batch files both, and no repeat of a key files the other twin into the same place |
| MG64 | Key refusals | Task and drawer destinations, a stale key, and a source named twice refuse before writes; messages name the task by its title; an unusable destination is reported first |
| MG65 | What a merge reports | `planned_paths` and `write_images` match the files that changed; `landing`, `retired`, and `target.line` name the right lines after settling; a dry run equals the live run |
| MG66 | Summary | One sentence per destination and tense; merged sources are not counted again; a refused or failed merge has none |
| MG67 | Text beside the bullet | In an area or a prose note, by merge or plain capture: text or a table on the line below the heading gets a blank line above it, text on the line below the last bullet stays with that bullet, and nothing else changes; `landing` and `target.line` name the right lines, line endings are kept, and a re-run is `unchanged` |
| MG68 | Merged under another label | With another label in `relations.merge_labels`, `bob task restore` refuses the merged task and capture asks no email question; `merged into` always counts, even when the config cannot be read |

The current test names for those vectors are:

| ID | Test |
| --- | --- |
| MG1 | `mg1_title_only_source_lands_as_one_requirement` |
| MG2 | `mg2_nested_drawers_travel_under_the_source_requirement_without_flattening` |
| MG3 | `mg3_daily_note_link_stays_on_source_and_copy_has_no_anchors` |
| MG4 | `mg4_tables_and_fences_are_rebased_as_authored_payload`, `mg_successful_merge_fixtures_hold_identity_reconcile_and_repeatability` (wrapper-free body fixture) |
| MG5 | `mg5_open_dependents_repoint_with_mirrors_and_provenance`, `mg5_shared_dependent_dedups_to_one_target_link`, `repoint_preserves_unresolved_links_and_field_breadcrumbs`, `idless_open_dependents_are_refused_for_task_and_section_merges`, `relation_policy_controls_mirrors_and_preserves_existing_mentions`, `malformed_linked_from_refuses_only_when_mirror_is_enabled` |
| MG6 | `mg6_target_prerequisite_on_source_is_never_repointed` |
| MG7 | `mg7_repoint_cycle_refuses_the_whole_batch`, `cycle_checks_include_project_and_inherited_resident_edges` |
| MG8 | `mg8_starts_after_successors_are_reported_untouched`, `successor_orphans_use_only_the_supplied_normalized_labels` |
| MG9 | `mg9_repoint_lands_before_cancel_without_transient_recovery`, `mg9_source_prerequisites_are_retained_and_reported` |
| MG10 | `mg10_existing_target_link_suppresses_merge_offer` |
| MG11 | `mg11_blocked_target_is_not_offered_after_pruning` |
| MG12 | `mg12_offer_uses_earliest_removed_slot_and_selected_pick_semantics`, `mg12_picked_slot_rebases_after_same_daily_note_edits_and_source_permutations` |
| MG13 | `mg13_section_merge_with_open_dependents_refuses`, `mg13_section_provenance_writes_one_cancel_log_entry`, `idless_open_dependents_are_refused_for_task_and_section_merges`, `section_batch_logs_each_source_and_retry_is_write_free`, `section_retry_ignores_matching_prose_fences_and_later_task_logs` |
| MG14 | `mg14_section_slug_near_duplicate_refuses` |
| MG15 | `mg15_section_slug_title_cases_and_exact_literal_preserves_text` |
| MG16 | `mg16_rerun_against_same_target_is_unchanged`, `mg16_public_planner_rerun_has_no_writes_and_serializes_source_order`, `planner_validates_duplicates_and_source_structure_before_retry_filtering`, `unchanged_retry_skips_unrelated_preexisting_dependency_cycles`, `closed_label_gesture_writes_only_relations_and_keeps_unrelated_entries` |
| MG17 | `mg17_production_reconciliation_is_a_noop_after_merge`, `mg17_closed_nested_task_copy_strips_identity_and_reconcile_is_noop` |
| MG18 | `mg18_archive_planner_repairs_merged_from_to_tombstone_archive` |
| MG19 | `mg19_shared_key_with_merge_labels_drops_everywhere_once`, `mg19_three_list_warnings_stay_byte_identical` |
| MG20 | `mg20_source_groups_keep_typed_order_after_existing_entries` |
| MG21 | `mg21_repoint_absorbs_plain_links_and_reconcile_is_a_noop` |
| MG22 | `mg22_first_req_scoops_loose_notes_and_leaves_a_tidy_block` |
| MG23 | `mg23_task_with_reqs_and_notes_appends_req_without_touching_notes` |
| MG24 | `mg24_prj_task_scoops_loose_notes_into_project_notes_section` |
| MG25 | `mg25_source_req_chain_depth_is_enforced_after_wrapping` |
| MG26 | `mg26_drawer_and_section_destinations_keep_plain_title_bullets` |
| MG27 | `merge_sase_recipe_adopts_once_in_its_zone_and_stays_out_of_req_copy`, `merge_sase_recipe_keeps_target_and_coalesces_identical_sources` |
| MG28 | `merge_sase_recipe_conflicts_and_invalid_ownership_refuse`, `merge_sase_recipe_conflicts_when_machines_differ` |
| MG29 | `merge_sase_recipe_stays_on_source_for_drawer_destination` |
| MG30 | `mg30_a_question_with_no_answer_adopts_the_sources_answer` |
| MG31 | `mg31_a_question_keeps_its_own_answer` |
| MG32 | `mg32_a_target_that_is_no_question_gets_the_answer_as_a_note` |
| MG33 | `mg33_a_source_with_two_answers_refuses_only_when_one_would_be_adopted` |
| MG34 | `mg34_the_first_answered_source_wins_and_the_rest_become_notes` |
| MG35 | `mg35_a_reading_sent_to_a_section_is_linked_and_stays_open`, `merge_links_a_reading_in_a_section_and_leaves_its_task_alone`, `transfer_links_a_reading_in_a_section_and_shows_only_that_section` |
| MG36 | `mg36_refusals_that_protect_a_cancelled_source_skip_a_reading` |
| MG37 | `mg37_only_a_bullet_in_that_section_counts_as_already_linked` |
| MG38 | `mg38_one_line_merges_tasks_and_links_readings_in_typed_order` |
| MG39 | `mg39_what_reference_sync_reads_decides_what_is_a_reading` |
| MG40 | `mg40_tasks_drawers_and_earlier_section_merges_treat_a_reading_as_a_task` |
| MG41 | `mg41_a_bare_record_takes_dated_and_signed_notes`, `merge_into_a_note_writes_the_title_a_capture_would`, `merge_into_a_note_reports_the_note_and_its_section` |
| MG42 | `mg42_a_record_section_takes_undated_notes` |
| MG43 | `mg43_a_prose_section_takes_plain_notes` |
| MG44 | `mg44_notes_without_tasks_take_no_checkboxes`, `each_checkbox_form_becomes_a_plain_bullet`, `a_moved_code_block_follows_its_note_and_keeps_its_own_lines` |
| MG45 | `mg45_a_note_that_takes_no_merge_says_what_to_name`, `merge_refuses_a_note_that_takes_no_tasks_before_writing` |
| MG46 | `mg46_a_retry_finds_the_same_place_however_it_is_named`, `merge_into_a_note_without_tasks_passes_every_check` |
| MG47 | `mg47_a_reading_is_linked_in_a_note_without_tasks` |
| MG48 | `mg48_the_album_index_lands_between_the_record_and_the_source` |
| MG49 | `mg49_several_sources_land_in_typed_order` |
| MG50 | `mg50_a_notebook_takes_stamped_notes`, `merge_into_a_note_writes_the_title_a_capture_would`, `a_note_lands_after_the_last_one_in_its_region`, `a_yaml_list_is_not_a_note` |
| MG51 | `mg51_a_notebook_note_takes_unstamped_notes_beneath_it`, `a_sub_note_follows_what_its_parent_holds` |
| MG52 | `mg52_a_notebook_target_reports_its_place`, `merge_into_a_note_reports_the_note_and_its_section` |
| MG53 | `mg53_several_sources_stay_apart_in_a_notebook`, `several_notes_share_a_section_they_create` |
| MG54 | `mg54_a_task_in_a_notebook_is_no_source` |
| MG55 | `a_task_merges_into_every_kind_of_note`, `a_reading_is_linked_in_every_kind_of_note_and_stays_open`, `a_later_item_sees_what_an_earlier_item_changed`, `a_signed_capture_signs_a_dated_record_note` |
| MG56 | `notes_that_take_no_merge_are_refused_before_any_write`, `destinations_that_hold_no_tasks_are_refused_alike_in_both_parsers`, `an_album_address_without_a_record_needs_one_in_both_parsers` |
| MG57 | `a_filed_task_leaves_today_and_reconcile_changes_nothing` |
| MG58 | `a_quoted_section_keeps_its_spelling_in_every_note_type` |
| MG59 | `a_merge_into_a_section_lands_where_a_capture_does` |
| MG60 | `a_repeated_merge_names_the_heading_it_wrote_to` |
| MG61 | `a_merge_writes_the_configured_label` |
| MG62 | `a_keyed_source_plans_what_its_id_would`, `a_task_with_no_id_files_like_one_with_an_id`, `a_vault_that_holds_the_temporary_id_is_left_alone` |
| MG63 | `equal_tasks_are_never_filed_twice`, `a_repeated_key_never_files_an_equal_task` |
| MG64 | `a_keyed_refusal_names_the_task_by_its_title`, `a_refused_or_failed_merge_has_no_summary` |
| MG65 | `a_merge_reports_what_it_writes_and_where`, `a_landing_follows_an_equal_bullet` |
| MG66 | `a_summary_says_what_a_merge_did_in_one_sentence`, `a_refused_or_failed_merge_has_no_summary` |
| MG67 | `a_filed_bullet_stays_apart_from_the_text_beside_it`, `a_bullet_stays_apart_from_the_text_beside_it`, `a_bullet_above_a_block_of_its_own_adds_nothing` |
| MG68 | `a_task_merged_under_a_configured_label_is_never_restored`, `restore_refuses_every_configured_merge_label`, `a_merge_under_a_configured_label_is_exempt` |

Merge-line origin coverage is pinned by
`merge_origins_mark_only_inserted_req_blocks_after_notes_scoop` for one and two
sources. It records only the inserted req blocks, including their copied child lines,
after the first-req scoop moves existing notes. MG30 pins the origin of an
adopted answer.

The JSON wire shape is pinned by
`merge_record_and_offer_json_use_snake_case_and_omit_absent_fields`.

## 13. MI vector index

Each MI row names the preimage, the `<` gesture, and the byte-exact
postimage expectation. The test index below points to executable coverage;
grammar and picker vectors remain owned by their sibling phases.

| ID | Covers | Phase |
| --- | --- | --- |
| MI1 | `T @n^t < @a+x`: T created; x's req and notes land under T; x is `[-]` with `merged into [[n#^t]]`; T has LINKED FROM | execute |
| MI2 | Several source reqs keep typed order after T's existing reqs; loose notes move to Notes | execute |
| MI3 | Equivalence: `<` item identical to two-item `>` draft, vault bytes identical | execute |
| MI4 | Same-note T and source stage one postimage; same-note copy has no anchors and no collisions | execute |
| MI5 | Dependents re-point to T; a cycle through T's own `&` refuses; shared dependents counted once | execute |
| MI6 | Closed, recurring, `^prj`, open-subtask, duplicate, alias, overlapping, and missing sources refuse; vault byte-identical | execute |
| MI7 | Every context-table refusal row with its code; `@n+t < @a+x` and `@db < @a+x` carry the `>` rewrite | grammar |
| MI8 | Lexical: prose `<`, `<=`, `<<`, autolinks, code, glued (rewrite), `\<` whole-clause escape, terminal `<`, `< +q`, `< @r`, `< @r+`, extra text (rewrite), second `<`, Unicode and multi-line spans, editor/execution agreement | grammar |
| MI9 | Offers: plain T offered at the earliest vacated slot; `:id` T gets no offer; `%s<N>`/`&` T gets no offer while the prune lands | execute |
| MI10 | `merge_labels: []` still merges and writes `merged into` | execute |
| MI11 | Re-submit: explicit-ID collision refuses; auto-ID retry refuses with “already merged into …”; zero writes | execute |
| MI12 | Atomicity: a bad second source or later bulk item leaves no T and no retired source; guarded-write rollback | execute |
| MI13 | Task-list header with `- T < @a+x` bullets works per bullet | grammar (parse), execute (write) |
| MI14 | `&`/`*`/`~`/merge-label `~~` naming a source, or any merge-label `~~`, refuses `merge_in_source_also_marked` | grammar, execute |
| MI15 | ID-less T mints an ID; dry run persists nothing; preview and `merges[]` show it | execute |
| MI16 | Dry run identical to commit under a fixed clock and snapshot; `bob task reconcile` is a no-op afterwards | execute |
| MI17 | JSON: kind stays `task`; `target.created: true`; task-block roles and `origin`; `merge_in_pending` | execute |
| MI18 | Pickers: merge-only rows, ID-less rows, exclusions, continuation, `+` toggle, capture-related exclusion and `marker_at` | assist |

The acceptance and earlier-phase test names for these vectors are:

| ID | Test |
| --- | --- |
| MI1–MI2 | `merge_in_creates_target_and_appends_sources_after_authored_notes` |
| MI3 | `merge_in_bytes_match_the_equivalent_two_item_transfer`, `merge_in_equivalence_covers_same_note_drawers_and_configured_labels`, `selected_merge_in_offer_matches_two_item_transfer_without_freshness`, `merge_in_selected_and_unselected_offer_bytes_match_transfer` |
| MI4 | `merge_in_same_note_anchor_collision_repairs_payload_and_inbound_link`, `merge_in_equivalence_covers_same_note_drawers_and_configured_labels`, `transfer_merge_origins_cover_renamed_anchors_and_drawers` (shared merge engine; copies strip anchors) |
| MI5 | `merge_in_repoints_shared_dependents_and_cycle_refusal_is_atomic`, `transfer_merge_refusals_are_atomic_and_coded`, `structural_refusals_cover_nested_open_tasks_and_destination_relationships`, `mg5_shared_dependent_dedups_to_one_target_link` |
| MI6 | `merge_in_source_refusal_matrix_is_atomic`, `merge_in_invalid_second_source_refuses_without_writes`, `canonical_duplicate_sources_refuse_without_writes`, `source_identity_and_task_structure_refusals_are_specific` |
| MI7 | `execution_needs_new_task_for_existing_destination`, `execution_needs_new_task_for_empty_left`, `editor_needs_new_task_carries_use_rewrite` |
| MI8 | `valid_merge_in_claims_two_sources_in_order`, `terminal_arrow_is_incomplete`, `bare_route_and_plus_are_incomplete`, `prose_comparisons_stay_unclaimed`, `later_real_clause_claims_after_prose_arrow`, `glued_arrows_claim_spacing_error`, `glued_non_sources_stay_prose`, `duplicate_sources_refuse`, `source_marker_and_suffix_reuse_transfer_codes`, `extra_text_has_move_before_rewrite`, `second_arrow_is_extra_text`, `utf8_and_bulk_offsets_are_absolute` |
| MI9 | `merge_in_suppresses_offers_for_blocked_and_already_linked_targets`, `merge_in_dry_run_matches_commit_and_reconcile_is_a_noop`, `selected_merge_in_offer_matches_two_item_transfer_without_freshness`, `transfer_merge_draft_global_picks_and_duplicate_offers` |
| MI10 | `merge_in_empty_label_config_still_merges_with_fallback_label` |
| MI11 | `automatic_id_retry_refuses_closed_source_without_a_second_target`, `explicit_id_retry_collision_refuses_without_writes` |
| MI12 | `merge_in_invalid_second_source_refuses_without_writes`, `later_merge_in_failure_rolls_back_the_earlier_new_task`, `merge_in_new_target_rolls_back_real_staged_files_on_source_replace_failure` |
| MI13 | `merge_in_task_list_bullets_write_each_target_and_source`, `task_list_bullets_claim_per_bullet` (parse portion) |
| MI14 | `every_resolved_relation_marker_conflict_refuses_without_writes`, `any_merge_label_incoming_relation_refuses_before_writes`, `execution_source_also_marked_refuses`, `execution_case_folds_routes_for_also_marked` |
| MI15 | `merge_in_creates_target_and_appends_sources_after_authored_notes`, `merge_in_human_output_prints_new_target_header_once` |
| MI16 | `merge_in_dry_run_matches_commit_and_reconcile_is_a_noop`, `mg17_production_reconciliation_is_a_noop_after_merge` |
| MI17 | `merge_in_creates_target_and_appends_sources_after_authored_notes`, `merge_in_pending_reports_single_complete_source_with_mergeability`, `merge_in_pending_preserves_typed_order_across_complete_sources`, `merge_in_pending_reports_source_level_errors`, `merge_in_pending_reports_closed_source_as_unmergeable`, `merge_in_pending_mergeability_matches_execution_refusals`, `merge_in_pending_finds_the_failing_bulk_item`, `merge_in_pending_finds_failing_list_bullet`, `merge_in_pending_is_dry_run_json_only`, `merge_in_note_and_vault_pickers_keep_only_mergeable_rows` |
| MI18 | `merge_in_note_and_vault_pickers_keep_only_mergeable_rows`, `merge_in_excludes_typed_sources_through_project_aliases`, `transfer_source_picker_keeps_idless_rows_for_add_block_id` |
