# Task dependency links

A task's prerequisites live as plain task dependency links on one
managed `⛓️ **DEPENDS ON:**` first-child line. That line is the source
of truth; the `[dependsOn::]` / `[id::]` fields are derived from it.
Each open prerequisite that other open tasks depend on carries a
generated `🧱 **BLOCKS:**` child listing those dependents (§14). Bob
maintains that line from Depends-On edges and never reads it back.
A closing label whose policy is `dependents: move` records the
hand-off on the closed source as a frozen `🧱 **MOVED:**` child
([§14.17](#1417-moved-lines); [task-relations.md §23](task-relations.md#23-moving-dependents)).
Nothing reads a MOVED line as input.
A Project Task (`^prj`) uses the same Depends-On line. While `^prj`
has its own reason to be Blocked, every open task in its note is
Blocked; that inheritance, `#prj_is_blocked`, and blocked-link
consumption are in §13.

Directed, optionally labelled task relations live on
`🪢 **LINKS:**` / `🪢 **LINKED FROM:**` lines beside these
dependency lines. They never block a task, though a label can hold its
agent ([§24](task-relations.md#24-agent-wait-labels)); see
[Task relations](task-relations.md).

This file is the contract every implementation cites. The Rust side is
`src/native/task_dependencies/` (parser, formatter, link form) plus the
reconciliation step in `bob task reconcile`
(formerly `bob task-status-hooks`, still accepted); the
JavaScript mirrors are the Depends-On grammar in bob-navigation-hotkeys,
the chip model in bob-ledger-tools, and the small recognisers in
task-status-cycler and block-id-prompt. Each implementation copies the
vector tables it needs from this file into its tests, citing the
section in a comment. If an implementation disagrees with a vector, fix
this doc first in the same change.

Navigation has two symmetric writers: the Depends on stage (§6) and the
reverse Blocks stage (§15). Both write the dependent's Depends-On line;
neither reads a BLOCKS line as input.

## 1. Vocabulary

- **Task Dependency Link** (aka **task dep link**, **dep link**): a
  plain, never transcluded Task Link to a prerequisite, placed on its
  dependent's Depends-On line, including a Project Task's.
- **Depends-On line**: the single managed first-child line that holds a
  task's dep links.
- **Dependent**: the task that owns the line.
- **Prerequisite**: a link target.
- **Blocked** stays the name of the derived `[?]` state.
- **Project dependency**, **project reasons**, **resident task**, and
  **consumption** are defined in §13. Ordinary tasks, including
  ordinary tasks inside project notes, keep the terms above.
- **Blocks line**, **owner**, and **frozen line** are defined in §14.

## 2. Grammar

Example:

```markdown
- [?] #task Make appt w/ Rahway Hospital for CT scan! [dependsOn:: body__hospital-swarm,
  sase_bug_bash__e2e-sase-8v] ^rahway
  - ⛓️ **DEPENDS ON:** [[#^hospital-swarm]] • [[sase_bug_bash#^e2e-sase-8v]]
  - 🗓️ **SCHEDULE LOG**
```

### 2.1 Writer form

- `⛓️` (U+26D3 U+FE0F), a space, `**DEPENDS ON:**`, a space, then links
  joined by `•` (U+2022, with one space on each side).
- **No aliases, embeds, or strikes.**
- Existing links keep their order. New links are appended, so removing
  a link and adding it again moves it to the end. Never re-sort.
- **Position:** the first direct child, or the second if a
  `❌ **CANCEL LOG**` child exists.
  - Reuse the task's existing child indent; otherwise use the parent's
    indent plus one tab.
  - Preserve the note's line endings and its final-newline state.
  - Legacy Sub-projects rows stay where found. Current child projects live in
    the host's separate `## Projects` catalog; a BLOCKS line follows the
    Depends-On subtree (§14.5).
- **Empty list:** delete the line and remove the field. There is no
  placeholder.

### 2.2 Reader tolerance

Writers canonicalise all of these:

- the emoji is missing, or is the legacy `🔗`; VS16 is optional;
- the label is `DEPENDENCIES` instead of `DEPENDS ON`;
- the separator is `·`, `,`, or whitespace instead of `•`;
- a link is aliased, struck, or `!`-embedded;
- the line is a direct child other than the first.

### 2.3 Parse algorithm

1. Find the block links first (the shared link scanner, which already
   handles aliases, `!`, `~~`, and `[[#^id]]`), then check what
   surrounds them. Never split on separators, because an alias can
   contain one.
2. After removing the block links and the separators between them, the
   line must hold exactly the emoji (or nothing), the label, and
   whitespace. Anything else on the line makes it **malformed**.
3. Only a direct child of a `#task` line counts. Fenced code, nested
   lines, and blockquoted lines never count: a blockquoted task cannot
   own a Depends-On line (DP29; nav refuses dependency gestures there).

### 2.4 Managed child lines

Machine-owned direct children of a `#task` are a closed registry.
Every engine's Task Link, Pomodoro, section-title, tree-close,
strike/restore, and managed-line parsers must reject every other row.
The MC vectors in §11.8 pin that isolation.

No managed dependency line (Depends-On, BLOCKS, or MOVED) is ever a
Task Link. That covers Pomodoro promotion, consumption, successor
anchors, the plan budget (Rust and JS), completable sightings,
Pomodoro close / cleanup, and Task Link opening. None of those lines
is a tree-close or strike/restore target.

| Line | Owner | Writer | Slot | Recognisers that reject it |
| --- | --- | --- | --- | --- |
| `❌ **CANCEL LOG**` | any `#task` with a cancel history | nav cancel / decay cancel / `bob gcal sync` lifecycle cancel | first direct child | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, legacy Sub-projects, Schedule Log, Work Log, and Rotten Log parsers |
| `⛓️ **DEPENDS ON:**` | any `#task` with prerequisites | nav Depends on stage and Blocks stage (§15), capture `&` / `*` and §13.5.1 drops, reconcile R1–R10 | first direct child, or after a leading Cancel Log and [answer](task-anatomy.md#answer) | Task Link and Pomodoro scanners; section titles; BLOCKS, MOVED, legacy Sub-projects, Schedule Log, Work Log, Rotten Log, and Cancel Log parsers; tree-close and strike/restore |
| `🧱 **BLOCKS:**` | any open `#task` that other open tasks depend on (§14) | reconcile (authority); nav Depends-On writers; capture `&` / `*` and §13.5.1 drops | after the Depends-On subtree, else the Depends-On slot | same as Depends-On, plus the Depends-On parser (BK20) |
| `🧱 **MOVED:**` | a closed `#task` whose closing label moved dependents ([§14.17](#1417-moved-lines)) | moving closing-label commits (capture, `bob task relate`, nav delegation); written once | after the last BLOCKS subtree, else after Depends-On, else the Depends-On slot; a later line goes after the last existing MOVED line | same as BLOCKS, plus the BLOCKS parser; mentions M2; drawer detection (managed line, not a reserved title) |
| `🧩 **Sub-projects:**` | an active project's `^prj` | none (legacy; sync retires it into the host's `## Projects` catalog) | legacy-only; never repositioned | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, Schedule Log, Work Log, Rotten Log, and Cancel Log parsers |
| `🪢 **LINKS:**` | any `#task` with outgoing relations | nav Links stage, capture `~` / `~~` ([task-relations.md](task-relations.md) §8) | after the last direct-child subtree of Cancel Log, answer, Depends-On, BLOCKS, MOVED, or a legacy Sub-projects row, else first | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, legacy Sub-projects, Schedule Log, Work Log, Rotten Log, and Cancel Log parsers; tree-close and strike/restore |
| `🪢 **LINKED FROM:**` | any writable `#task` that other tasks relate to | reconcile (authority); nav and capture courtesy writes ([task-relations.md](task-relations.md) §6–§8) | after the LINKS subtree, else in the LINKS slot | same as LINKS, plus the LINKS parser |
| `🗓️ **SCHEDULE LOG**` | any `#task` with a schedule history | nav Task Card / Schedule, capture `%p<N>` / `%s`, `bob task reroll` | after managed-dependency lines and any legacy Sub-projects child, above an [Agent Log](task-anatomy.md#agent-log) | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, legacy Sub-projects, Cancel Log, Work Log, and Rotten Log parsers |
| `🛠️ **WORK LOG**` and its dated entries | any `#task` with work history | capture `x`, Alt+N, Ctrl+Shift+Enter unlink | after managed-dependency lines and any legacy Sub-projects child, above an [Agent Log](task-anatomy.md#agent-log) | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, legacy Sub-projects, Cancel Log, Schedule Log, and Rotten Log parsers |
| `🥀 **ROTTEN LOG**` and its dated entries | any `#task` with a keep history | nav counted keep, Next keep reason, and decay-card Keep | on creation, the last direct child, but above an [Agent Log](task-anatomy.md#agent-log), then reused | Task Link and Pomodoro scanners; section titles; Depends-On, BLOCKS, MOVED, legacy Sub-projects, LINKS/LINKED FROM, Schedule Log, Work Log, and Cancel Log parsers |

## 3. Identity and link form

- **Prerequisite id.** Use the target's existing valid `[id::]` if it
  has one; it is never rewritten. Otherwise use the canonical
  `dependency_id(path, blockId)` (`note__path__blockid`), which the
  writer adds to the target. A target whose path cannot be encoded
  (spaces, dots) is refused **only when it has no `[id::]` yet**. Such
  a link is kept verbatim and warns (`unencodable_dependency_target`);
  it is never projected.
- **Link form.** Use the shortest form that is unambiguous under the
  hooks' resolver:
  1. `[[#^id]]` for a target in the same note;
  2. `[[basename#^id]]` when the basename is unique in the vault
     (case-insensitive);
  3. otherwise `[[dir/note#^id]]`, the full vault-relative path
     without `.md`. Links into `done/` always keep this explicit path
     form even when the basename is unique: basename links do not
     search `done/`, so the short form would stop resolving.
- **Field placement.** `[dependsOn:: a, b]` (comma-space) and `[id:: x]`
  go inside the Tasks suffix:
  - to the right of the freshness group
    (`[fresh::] [refresh::] [keeps::] [unblocked::]`), because both
    Rust Tasks parsers stop at the first unknown key, and those four
    are run-extending non-Tasks keys;
  - before a trailing `^block-id`;
  - in Tasks key order (`id` before `dependsOn`).
- **Field order.** The field mirrors the line's order.

## 4. Reconciliation (the hooks)

### 4.1 Scope and timing

- Only _open_ dependents are reconciled: status types Todo,
  In Progress, and On Hold, which includes `[?]`. Closed tasks are
  never touched.
- The step runs on the whole vault on every run, before edges and
  Blocked derivation, inside the existing guarded write.
- The previous daily note snapshot is never written. A target that
  lives in the previous daily note and has no `[id::]` keeps its link
  verbatim and warns (`previous_daily_target`); it is never stamped
  and never projected.

### 4.2 The dependency set

The dependency set is the managed line's links, deduplicated by
(path, block id). Links elsewhere in the task block are content and do
not contribute dependency edges. `^prj` uses this same table: R1–R10,
with no R0 or D3.

| # | Situation | Resolution |
| --- | --- | --- |
| R1 | Well-formed line | `[dependsOn::]` := the ids of the set's resolved task targets, in set order. Targets without `[id::]` get one. Field ids not accounted for are dropped, reported in the projection detail, and warned about (`dependency_field_ids_dropped`), except breadcrumbs (R4). |
| R2 | No line, field present | **Adopt** each adoptable field id that resolves to a task with a `^block-id`: write a canonical line. Ids that can't be adopted stay in the field and are warned about (`unadoptable_dependency_id`). |
| R3 | A link doesn't resolve | **Heal** it when exactly one scanned task has both the link's block id and one of the dependent's unaccounted field ids. Rewrite the link to that task's location in the shortest form, then apply R1. |
| R4 | A link doesn't resolve and can't be healed | Keep it verbatim and warn (`unresolved_dependency_link`). It never blocks. While any unresolved link remains, keep the dependent's unaccounted field ids as **heal breadcrumbs**, so a task that is cut now and pasted later still heals. |
| R5 | Resolves to a non-task block | Keep it and warn (`non_task_dependency`). It is not projected. |
| R6 | Points to its own task | Not projected; warn (`self_dependency`). |
| R7 | Cycle | Keep it (every member stays Blocked) and warn (`dependency_cycle`) with the path. |
| R8 | Retired child reader | Links in other task-body children are content and never dependency edges. |
| R9 | Label but no links | Delete the line and remove the field. |
| R10 | Malformed line | No change for that dependent; warn (`malformed_dependency_line`). Projection outputs count as structural, so notes modified less than 2 s ago are deferred by the quiet interval. |

### 4.3 Refinements beyond the table

- **Canonicalise.** A well-formed but non-canonical line is rewritten
  to the writer form with the same targets: label and emoji variants,
  other separators, `!`, `~~`, and aliases.
- **Archive targets.** A link that resolves into `done/` through the
  existing archive catalog is a resolved, _closed_ prerequisite. Its id
  is kept, it is never warned about, and it never blocks. Archive links
  keep the explicit `done/` path form from contract §3; it is the only
  form the hooks re-resolve, and it binds the JS canonicalisers too.
- **Removals.** Never infer a removal from a _missing_ line (R2 adopts
  instead). Do infer removals from a _present_ line.
- **No moves.** The hooks never move or reorder lines.
- **Output.** Report every change:
  - `dependency_projection_updates`, entries of kind
    `dependent_field`, `target_id`, or `line_removed`;
  - `adopted_dependency_lines`;
  - `healed_dependency_links`;
  - `canonicalized_dependency_lines`;
  - `dependency_warnings`, entries of `{kind, path, line, detail}`.
    Kinds are `unresolved_dependency_link`, `unadoptable_dependency_id`,
    `non_task_dependency`, `self_dependency`, `dependency_cycle`,
    `malformed_dependency_line`, `previous_daily_target`,
    `unencodable_dependency_target`, and `dependency_field_ids_dropped`.

## 5. Dependency semantics

- **Blocked.** A task is `[?]` while any prerequisite is open (AND,
  finish-to-start), while its `scheduled` date is in the future, or
  while it lives in a blocked project (§13). Done and Cancelled
  prerequisites stop blocking.
- **Promotion.** Pomodoro roots promote their prerequisites to
  Next/In Progress along the reconciled set: managed line links, plus
  a resident's inherited `^prj` Depends-On links (§13).
  Strongest rank wins, the walk is cycle-safe, and recovery uses the
  same edges. Dependency promotion never raises a `^prj` target into a
  lane; a direct Task Link raises `^prj` to Next like any other task.
  The walk continues through it to that project's own Depends-On links.
  Lanes are sticky, and they do not survive Blocked.
- **Consumption.** A Blocked task keeps no live Task Link under
  today's open Pomodoros. A gesture that would create or keep such a
  link promotes the task's open prerequisites (own plus inherited)
  along those edges and then drops the link, except the own-schedule
  pull-forward in §13 and capture's own-prerequisite drop in §13.5.
  `bob task reconcile` does the same for stale links. Capture
  and reconcile consumption match by resolved identity, keep authored
  notes under a consumed link-only bullet, and remove only entries their
  own pass emptied (PDL8–PDL10, §13.5). Capture also reports
  `consumed_links[]` and `removed` blocks (PDL11). Task completion
  retirement removes only entries its batch emptied. Closed Pomodoros
  with recorded time stay as history. bob-plugins Depends-On consumption follows
  the same PDL8–PDL10 rules and leaves closed timed rows as history (PDL13).
- **Not edges:** `#^ref` embeds and archived targets.
- **Visibility.** An open prerequisite that other open tasks depend on
  carries a generated `🧱 **BLOCKS:**` child listing those dependents
  (§14). The line is never a dependency edge: deleting every BLOCKS
  line changes nothing about blocking, promotion, scheduling,
  successor offers, fields, or authored edges. Chips on it show what
  finishing the task would free.
- **Closing.** Closing a dependent **never** closes its prerequisites.
  Embedded-tree closes in capture `x` and the cycler ignore
  Depends-On lines.
- **History.** Closed prerequisites stay on the line as history and
  show as muted chips. Prerequisites never prevent closing a dependent
  by hand.
- **Adding a dependency** sets the dependent to `[?]` if the target is
  open. On `^prj`, every open resident becomes `[?]` too. If the
  dependent was `[*]` or `[/]`, an open target rises to at least that
  lane (`getDependencyPromotionStatus`); a `^prj` target is never
  raised. An add that leaves the dependent `[?]` also consumes the
  dependent's own live links in today's open Pomodoros, together with
  any emptied entry.
- **Adding a dependency from the prerequisite side.** Naming T from
  the blocker N writes the same Depends-On edge as adding N from T:
  T's `⛓️ **DEPENDS ON:**` line gains N, N's `🧱 **BLOCKS:**` line is
  the generated mirror, and T becomes `[?]` with the usual promotion,
  freshness, and consumption side effects. Capture `*note:block-id`
  is the CLI writer (`docs/capture.md`); the reverse Blocks stage
  (§15) is its Obsidian twin. The stage works from an existing N. Its
  lane follows the ordinary transfer and may become `[/]`, but N
  is never stamped for its target-ID, lane, or BLOCKS edits. A
  `^prj` N is never raised. Capture caps only a newly captured N at
  Next `[*]`. A `^prj` T whose project contains N (or a
  descendant of that project) is refused.

- **Removing a dependency** recovers the dependent to its derived rank
  _immediately_ when no open prerequisite, no future `scheduled` date,
  and no remaining project reason remain. Otherwise it stays `[?]`.
  Removing the last project reason recovers residents that have no
  own reason. Obsidian's recovery index reads the same live notes as
  reconcile, skipping `_conflicts/`, `_generated/`, `_templates/`,
  `done/`, and dot-directories. A dangling link to a block id no scanned
  task carries never defers recovery. The hooks keep the final word.
- **Closing.** Closing a planned prerequisite links the dependents it
  fully unblocked into its slot (§12).
- **Plain links.** Adding a dependency absorbs the pair's plain links in
  both directions; releasing it never resurrects them. The full tie
  contract — vocabulary, invariant, writer table, tie fields, and PT
  vectors — lives in [task-relations.md §22](task-relations.md#22-plain-links-and-dependencies).

## 6. The Depends on stage (navigation-hotkeys)

### 6.1 Entry points

| Cursor | Gesture | Edits |
| --- | --- | --- |
| A task line | Space then `⇧B` on the Task Card, or Ctrl+Shift+Alt+B | this task's Blocks stage (§15) |
| A dedicated Task Link | Space then `⇧B`, or Ctrl+Shift+Alt+B | focuses the linked note before opening its Blocks stage on the linked task (§15) |
| A task line, counted | `N<Space>` then `⇧B`, or `N<Ctrl+Shift+Alt+B>` | these sources in order; each picked task gains every source as a prerequisite (§15) |
| A `#task` line | Space then `b` on the Task Card (Blocked by), or Ctrl+Shift+B | this task; on `^prj`, the line plus resident side effects (§13) |
| Anywhere on a Depends-On line, including inside a link | Space (skips the card and the property step) | the **owning** task, never the link under the cursor |
| A dedicated Task Link | Space then `b`, or Ctrl+Shift+B | focuses the linked note's tab (opening it if needed) before opening the stage on the **linked** task, named in the title |
| A task line, counted | `N<Space>` then `b`, or `N<Ctrl+Shift+B>` | this task plus the next N (existing add-to-all/remove-from-all, `k/n` badges, no Tab marks) |
| A chip | `＋` / hover `×` | opens the stage / removes that prerequisite |
| Anywhere | palette command **Edit task dependencies** (`edit-task-dependencies`, no default hotkey) | the task under the cursor |
| Prose with several links, or a selection spanning tasks | any | refused with a short reason |

Layout reuses the `bob-cnp` modal styling, with `CURRENT` and
`RESULTS` sections (plus a `BLOCKED` section on an empty filter), a
search row, and a footer of
`↑↓ navigate · ⇥ mark · ↵ toggle · esc dismiss`.

### 6.2 Pool

- Source: the Tasks plugin cache (`getTasks()` when `getState()` is
  `"Warm"`; Tasks 8.4.0 exposes `id` and `dependsOn` on each task).
  An authoritative Warm cache with zero tasks still counts as ready;
  open-buffer tasks participate and no vault fallback runs merely
  because the task array is empty.
- Task rows from paths containing the exact `_conflicts` segment are
  excluded from the cache and vault pool. The edited owner note still
  supplies its own text for CURRENT, including same-note links; copies
  open in other tabs stay out of the pool.
- Open editor buffers override the cache for their notes, so unsaved
  edits count.
- If the cache isn't ready, the stage opens immediately from open
  buffers, then falls back to a vault scan that reads and prepares
  note snapshots in bounded chunks, yielding to the event loop
  between batches. The refresh is tied to a request generation:
  dismissal, leaving the dependency stage, or a newer request
  abandons obsolete work before painting, preserving the query,
  valid marks, and the complete parent set. Read failures are
  skipped without an unhandled rejection.
- Never read from disk on a keystroke; search and navigation perform
  no disk reads.

RESULTS rows include open tasks that pass the `#task` global filter,
including `ref/`, inbox, Blocked, and `#hide` (`#hide` tasks are muted
and ranked last). Excluded: daily notes (`YYYY/YYYYMMDD.md`), `done/`,
`_templates`, `_generated`, `_conflicts` (matched as a path segment),
dot-dirs, fenced code, and the dependent itself. CURRENT rows resolve
against everything, including closed, archived, hidden, and missing
targets, so any of them can still be removed.

### 6.3 Ranking

The stage ports `capture_link_tasks.rs::rank`:

- Every term must match. Each term scores its best tier across the
  cleaned description, `route:blockId`, block id, note route, and
  section heading: field prefix 3, word prefix 2, substring 1,
  in-order subsequence 0. Scores are summed. The description is searched
  without its agent links, and a term can match one of the task's
  [agent IDs](agents.md#find-task) instead.
- The strongest agent ID match leads. Naming a task's agent or bead
  puts that task first.
- Match score comes next: a Blocked candidate that matches better ranks
  above Ready ones inside RESULTS. Ties order open candidates, then
  Blocked, each in canonical order: same note in document order, then
  In Progress, Next, Ready (by path, then line), then `#hide`.
- Blocked rows keep their muted title and a 🔒 badge that names what
  blocks the candidate, counted from its own
  Depends-On line whether or not it carries a `^blockId`: `🔒 waits on N`
  only when N >= 1 open prerequisites remain (the stage never shows
  `waits on 0`); with no open prerequisite, a future
  `[scheduled:: YYYY-MM-DD]` reads `🔒 scheduled YYYY-MM-DD`, and otherwise
  the row reads `🔒 blocked`.
- An empty query shows CURRENT, then open tasks in the same note, then
  the In Progress and Next lanes. Every score ties there, so any
  Blocked rows follow the open ones under a BLOCKED header.
- At most about 60 rows render, counted over the merged score order,
  so a strong Blocked match is never folded behind weaker Ready rows.
  Typing reaches the rest.
- Matched characters are highlighted.
- The row badge shows the block id, never the path-encoded id.

### 6.4 Keys and guards

| Key | Action |
| --- | --- |
| type | fuzzy search |
| ↑ / ↓, ^N / ^P | move |
| ↵ | **toggle** the highlighted row (add if absent, remove if present) and close; with marks, apply every mark; on a ⇄ row, convert the tie (absorb on one press) |
| ⇥ | mark or unmark the row (`＋ add` / `− remove` / `＋ id`) and move down |
| Esc | cancel; writes nothing and allocates no ids. Esc at a mint-confirm prompt (a mirror-side `^id` for an existing task) also cancels the whole gesture. |
| ⌃B / ⌃⇧B / ⌃L / ⌃⇧L | set the highlighted pair's tie to owner-waits / other-waits / plain-out / plain-in through `applyTieChange`; desired-state commands, never toggles; Ctrl only, never Meta; repeat and IME ignored; refused with marks or in a counted session |

Guarded rows are disabled and show their reason: the dependent itself;
a cycle (`⟲`), checked on the graph _after_ the whole batch, with the
path in a tooltip (the graph includes implicit resident → `^prj`
edges, and trialing a `^prj` add also trials resident → target for
every open resident, §13); a `^prj` target inside the same project note
(`inside this project`); a target with no `[id::]` whose path can't be
encoded; a target or dependent that changed since the stage opened
(refuse, then reopen fresh). Removing a link is always allowed.

When a disabled cycle row already waits on this task, its consequence
strip offers `⟲ It waits on this task · ⌃B reverses` only when the
reversal itself passes the live tie planner. A remaining third-task cycle,
stale row, or other eligibility guard keeps its plain reason and gets no
reversal chord.

### 6.5 Block ids

A `＋ id` row opens the existing block-ID stage when the change is
applied. It is pre-filled from the prompt policy (`suggestPromptBlockId`
in both prompt-owning plugins): the raw target headline seeds a compact
slug (named phrases first, then the first three meaningful prose words,
accents normalized, at most 32 characters), with uniqueness checked
against the **target's** note (all blocks, plus pending batch reservations),
so ↵ accepts it. A valid, free legacy `[id::]` is reused as-is (for example
`flights`); an invalid or taken value — including a path-qualified value
such as `Tasks__target` — falls through to generation. Collisions walk
`stem-2`, `stem-3`, … past nine. A batch prompts for one target at a time.
Highlighting a row never writes. Typing replaces the suggestion and Escape
writes nothing. Project conversion's automatic IDs still use the existing
`suggestBlockIdFromTask`; capture and successor minting (§11.7, §12) are
unchanged.

When the **dependent** (or a Blocks-stage source) has no `^block-id` and
the gesture needs one for a 🧱 BLOCKS mirror, a later mint-confirm
prompt uses the SB pipeline (`mintDependentBlockId`) rather than
`suggestPromptBlockId`. The input is pre-filled with that mint, the
subtitle names the mirror and the task's note/line, and ↵ writes `^id`
only — never `[id::]`. Several id-less dependents in one gesture are
prompted `ID k of n` with shared reservations. Target `＋ id` prompts
still come first.

For a tie chord whose two tasks both need ids, the stage gathers both ids
before starting either preparation or dependency write. Escape at either
prompt leaves both notes unchanged. When both tasks are in one note, both
prepared task lines join the tie edit in the same editor transaction.

### 6.6 One gesture writes

1. **Prepare cross-note targets first.** Add the `^id` and `[id::]`
   through the open editor if the note is open, otherwise with a
   preimage-checked `vault.process`.
2. **Commit the dependent's note** in **one editor transaction** (one
   Ctrl+Z): the line, the field, same-note target ids, status effects,
   and `[fresh:: today]` via
   `api.freshness.stampLine`. On `^prj` the same transaction also sets
   every open resident `[?]` with `#prj_is_blocked` when any added
   target is open, and transfers the strongest lane among `^prj` and
   its residents onto each open prerequisite (never onto a `^prj`
   target, §13). The dependent's note, and any note whose task this
   gesture promotes, settle through bob-ledger-tools `api.taskSettle` v1.
   That settle covers the local schedule rule, status groups, and badge
   row. See [Writers settle note-local structure](task-status-hooks.md#writers-settle-note-local-structure).
3. **Consume Pomodoro links after a newly Blocked dependent.** The live
   links of every newly Blocked dependent — including `^prj` and its
   newly Blocked residents — are removed from today's open Pomodoros;
   any entry emptied by that cleanup is deleted in the same write when
   the daily note is the edited note and in a follow-up write otherwise.
   Counted writers are included. A cleanup failure shows the `Pomodoro
   links not removed` chip and is never rolled back; reconcile repairs it.
4. **If preparation fails**, the dependent is untouched. An unused
   target id is acceptable; a link to an unprepared target is not.
5. **Absorb plain links on every add** (`docs/task-relations.md` §22).
   Counted and marked adds absorb the same way as single adds. Same-note
   LINKS drops (the dependent's and any same-note target's, plus LINKED FROM
   courtesy) fold into the one transaction. Cross-note drops ride that note's
   BLOCKS follow-up write when one exists, else a standalone tie follow-up,
   always after the dependency commits. A note that cannot be absorbed
   (unwritable, malformed, uncertain) keeps its entry for reconcile. The
   notice gains `· replaced the 🪢 link`, or the honest
   `· 🪢 link not removed (reconcile will fold it)` suffix.

**Tie conversions.** `applyTieChange` re-reads the pair and checks the
stage snapshots before writing. It uses this guarded Depends-on writer for
owner-waits changes and the Blocks writer for other-waits changes. Same-note
LINKS changes and their LINKED FROM mirror fold into the dependency writer's
transaction, so one Ctrl+Z restores the prior tie. A same-note reversal
commits both dependency edits in that one transaction. Across notes, it
commits the dependency side first; a failed dependency write leaves the
relation side untouched, while a successful release adds the plain link
through `applyRelationEdit`. If that later link write fails, the dependency
remains released and the notice says `· 🪢 link not added`. A cross-note
reversal removes first, then adds, reporting
`· dependency reversal incomplete` on a partial failure. For a same-note
reversal, both dependency plans retain their status, freshness, Pomodoro,
project, and BLOCKS effects; task ids are resolved again after line edits
before freshness stamps are written.
Dependency-add absorption keeps its existing reconcile-fold failure notice.

Nav applies editor writes as line-level edits, never a whole-note
replacement, so the cursor stays on the task line the gesture started
on and the viewport does not move; the review-walk advance on a `]s`
landing is the one intended exception.

Removing `^prj`'s last reason (the stage, Ctrl+D on the row, or api
v3) recovers `^prj` and every resident without its own remaining
reason through the gate in the same write: the tag is stripped and
`[unblocked::]` is written on Ready recoveries. Hand edits to `^prj`'s
Depends-On line keep the mirror's field behavior; resident side
effects of hand edits are reconcile's.

### 6.7 Notices

- `⛓ Now waits on "File for unemployment" · Blocked`
- `⛓ Now waits on "File for unemployment" · Blocked · removed 1 Pomodoro link`
- `⛓ No longer waits on "Launch swarm…" · Ready again`
- `⛓ 2 added · 1 removed · Blocked (1 open)`
- `⛓ Project waits on "Fix LinkedIn now" · 2 tasks Blocked · removed 2 Pomodoro links`
- `⛓ Project no longer waits on "Fix LinkedIn now" · 2 tasks Ready again`

### 6.8 Plain-link and dependency ties

The Depends on, Blocks, Links, and Linked from stages show the other tie on
each eligible task row in a trailing pill cluster. `⛓ prerequisite` means this
task waits on that row; `🧱 dependent` means that row waits on this task. `🪢
linked` and `🪢 links here` show plain links in the outgoing and incoming
directions. Each stage hides the tie it edits natively. The dependency stages
also show labelled relations as muted pills. Incoming relation pills use the
live relation index and are omitted while that index is unavailable.

When Enter would convert the other tie, the row badge is `⇄ add`, `⇄ block`,
`⇄ link`, or `⇄ link here`. With an empty filter, Links and Linked from place
dependency-tied rows in a `TIED BY A DEPENDENCY` band; Depends on and Blocks
place plain-linked rows in a `PLAIN LINKS` band. These rows move out of RESULTS
and remain actionable. The Links subtitle counts tasks tied by a dependency;
Depends on and Blocks count plain links. Links no longer says `does not block`.

Depends on adds a consequence strip under the selected row. CURRENT explains
whether removing the wait makes this task Ready, leaves it Blocked, or leaves
its status unchanged; it ends with `⌃L keeps a plain link`. An open result
states that this task becomes Blocked, includes its lane and Pomodoro effects,
from the owner's status, open-prerequisite count, and live Today link; it
labels a converted row `Replaces the 🪢 link`. Closed prerequisites keep the
status-unchanged copy. A `^prj` owner uses the Blocks project consequence copy.
Dependency pills name their plain-link chord (`⌃L` or `⌃⇧L`), and plain-link
pills name the `↵` conversion. On a cycle row whose opposite dependency can be
reversed, the strip names the reversing chord; chord footer hints are planned
against the stage snapshot and omit guarded or stale changes.

Links and Linked from release strips show a muted `⌃B` / `⌃⇧B reverses`
segment only when the opposite dependency plan is valid. Releasing the last
open `^prj` prerequisite also reports `unblocks N residents of ‹project›`.
When adding a dependency keeps a labelled relation on the pair, the notice
preserves its label, for example `⛓ Now waits on “X” · kept the "follow-up of" relation`.

When a hand-edited LINKS or Depends-On line creates a plain-link/dependency
overlap, the existing mirror shows one notice after the cursor leaves the
line: `"X" is already a dependency · reconcile will drop this plain link`.
The hand edit is left for reconcile to fold.

## 7. Chips (bob-ledger-tools)

```text
[?] Make appt w/ Rahway Hospital for CT scan!
    ⛓ depends on  ( ○ Launch swarm to find hospital )  ( ○ Run e2e on sase-8v ↗ sase_bug_bash )  ＋   waiting on 2
```

Rows inside a saved `_conflicts/` copy stay plain Markdown. Their links
are visible but do not become replacement widgets or live task chips.

### 7.1 Chip anatomy

- a miniature checkbox showing the target's status symbol, coloured
  with the existing `--task-status-*` tokens (no new palette);
- the cleaned description, cut at about 40 characters;
- `↗ note` for a target in another note;
- a tooltip with the full text, note path, status name, and
  `scheduled` date.

The row label `⛓ depends on` (BLOCKS rows: `🧱 blocks`,
`🧱 was blocking`, `🧱 moved`) starts the row in Live Preview and
Reading view, on the list marker's first line. With
[task anatomy marks](task-anatomy.md) on, the slot glyph names the row
and the label's emoji is hidden (`depends on`); it returns with that
toggle off.

### 7.2 States

| State | Look |
| --- | --- |
| Open, Next, In Progress, Blocked | coloured by status |
| Done | ✓, dimmed, struck text; more than three collapse to `✓×N` |
| Cancelled | muted ✕, visibly different from Done |
| Broken | dashed, `⚠ ^id not found` |
| Not a task | `⚠ not a task` |

**Summary:** `waiting on N` or `✓ all clear`. It is never written to
Markdown. `N` counts open prerequisites only: a broken link (DC7) or a
non-task block (DC8) never blocks per R4/R5 and never counts toward `N`,
so a Ready task with only such links reads `✓ all clear` beside its ⚠
chips. The ⚠ chip is the signal for those; the summary tracks blocking.

### 7.3 Interaction

- Click opens the target (Mod-click opens a new tab).
- Hover shows the native page preview.
- Hovering a chip shows a `×` that removes that prerequisite. A
  trailing `＋` opens the stage. Both go through nav api v1 and are
  hidden when it is absent.
- Putting the cursor on the line reveals the raw Markdown. Source mode
  stays raw.
- A Blocked prerequisite or dependent chip draws its own miniature
  block mark and reason (`docs/blocked-marks.md`), so the chip shows
  whether the critical path is waiting on work or on a date.

### 7.4 Implementation requirements

- Chips never change line height.
- Only visible ranges are processed, after a cheap `DEPENDS ON`
  prefilter. Ownership walks ancestors with line lookups; the note is
  never copied wholesale.
- Reading rows follow the same owning-line rules as Live Preview: the
  row's Depends-On line is owned by a `#task` list item (its parent item
  is the task, per DP30), outside blockquotes, and the row parses as
  `accept`/`empty` (never chips on DP16, DP19, DP20, DP29, or DP31).
- Each rendered list item maps by order to its own line: the k-th `li`
  in the rendered section is the k-th list-item line in the section
  range, with fenced lines skipped. Chip actions carry that order-mapped
  0-based line (contract §9).
- Actions stay hidden when the item and line counts disagree, or when the
  mapped line is not the expected owned Depends-On line.
- Data comes only from the in-memory Tasks memo.
- `aria-label`s, visible focus, colour never the only signal, and
  reduced-motion support.
- Wraps between chips, never inside one, including at phone width.
- Without the plugin, the line still reads:
  `⛓️ DEPENDS ON: ^hospital-swarm • sase_bug_bash > ^e2e-sase-8v`.

BLOCKS rows reuse this chip family with a reverse index, a 🔑
last-blocker badge, and `frees N` summaries (§14.9).

## 8. Other gestures

| Gesture | Behaviour |
| --- | --- |
| Ctrl+Shift+Alt+B or Task Card ⇧B | Opens the reverse Blocks stage on the source task; see §15 for entries, guards, previews, writes, and outcomes. |
| Ctrl+Enter on a link on the line | Closes or reopens the **target** only: root-only, no strike, no re-embed, no tree close. Dependents recover immediately. |
| Cycler strike/restore when a target closes or reopens elsewhere | Skips Depends-On lines. |
| Alt+] / Alt+[ on the line | Cycles the target of the link under the cursor. Never reformats the bullet. |
| Ctrl+Shift+Enter on the line | Refused, with a notice pointing to Space. |
| Ctrl+D on the Depends on row | Deletes the managed line and field, leaving other child content untouched, with immediate recovery. |
| Hand edits in Obsidian | Once the cursor leaves the edited line (short debounce), nav applies R1/R9 to that task. Deleting the whole line clears the field. Malformed lines are left alone. |
| `bob capture` `&note:id` (and the Bob Mac Capture `&` picker) | Adds prerequisites to a new task or an explicit `@note+id` dependent through the staged capture writer: new links append in typed order (repeats are no-ops), fields are derived from the managed line, and §5 Blocked/promotion applies in the same batch. Child links outside the managed line remain content. On `^prj`, `&` writes the Depends-On line and applies resident side effects (§13). It absorbs matching unlabelled LINKS in either direction, with writable generated LINKED FROM mirrors, under [task-relations.md §22](task-relations.md#22-plain-links-and-dependencies); labelled relations and protected history remain. Other link edits stay with Space and Ctrl+D. Same-capture `&-` / `&^id` (and the `*` forms) wire the same writers, also from and to [a new project's task bullets](capture.md#project-task-relationships); see [Dependencies within one capture](capture.md#dependencies-within-one-capture). See `docs/capture.md`. |
| `bob capture` `*note:id` (and the Bob Mac Capture `*` picker) | Adds the captured (or explicitly selected) task as a prerequisite of an existing open task T: the edge is written on T's Depends-On line, N's BLOCKS line is the generated mirror, and T's live Task Links are consumed (§13.5, PDL8–PDL11). It also absorbs a matching unlabelled LINKS entry in either direction and removes its writable generated LINKED FROM mirror ([task-relations.md §22](task-relations.md#22-plain-links-and-dependencies)); labelled relations and protected history remain. A new N is capped at Next. Existing owners, sub-bullets, and forced `--task`/`--route` mirror `&`. Same-capture `*-` / `*^id` use this writer, including a forward `*^id` onto a later `:id`. See `docs/capture.md`. |
| Ctrl+Shift+M move, `task archive` | The line moves with its task. Same-note links inside a moved block whose target stayed behind gain the source note path. Moving open tasks **into** a blocked project sets them `[?]`, tags them `#prj_is_blocked`, promotes verifiably open prerequisites to the strongest moved lane, and removes their live links from today's open Pomodoros in the move write. Moving them **out** strips the tag and recovers those without own reasons, writing `[unblocked::]` when [freshness.md §5](freshness.md#5-who-stamps) says to. Closed lines are never edited. |
| Ctrl+Alt+Shift+N (`create-project-note-from-task`) | Forward: the source's Depends-On line becomes the first child of `^prj`, and its inline `scheduled` stays on `^prj` (rebase same-note links to the source note; never seed that line as a Tasks row; skip the legacy Sub-projects child); the project lands blocked only for a carried open prerequisite or a future inline date. Reverse: the line becomes the restored task's first child and the date stays inline on its root task (links re-formed relative to the destination), with `#^prj` links repointed before Pomodoro cleanup so live links are consumed. `[?]` sources are accepted; blocked residents are tagged/recovered through the shared gate and live links are consumed when they enter a blocked project. Details in §13. |
| "Rewrite dependency navigation links" command, `migrate-dependency-bullets.mjs` | Deleted. They emit embeds. |

Gestures on a BLOCKS line — including the generated-line notice,
refused Ctrl+Shift+Enter, and Space acting on the owning
task — are in §14.8.

## 9. Plugin api v3 (navigation-hotkeys)

```js
app.plugins.plugins["bob-navigation-hotkeys"].api = Object.freeze({
  version: 3,
  openDependencyStage(ref),            // ref: { path, line } — any line of the task block or its Depends-On line
  removeDependency(parentRef, target), // target: { path, blockId }
  claimReviewWalkCompletion(editor),   // task-status-cycler's landed checklist Ctrl+Enter hook
  reviewWalk: Object.freeze({
    version: 1,
    capture(editor),          // sync, never throws: null (not on a landing) | { busy: true } | frozen origin
    continue(origin, outcome), // async, never throws: resolves { ok, advanced, stopped }
  }),
  notice: Object.freeze({
    version: 3,
    showUnblocked(model),     // additive: renders the Unblocked notice card (§12.6); returns true when shown
  }),
  quickRoll: Object.freeze({
    version: 1,
    keyLabel,
    preview({ content | lines, line, tier }), // sync, never throws: frozen preview result
  }),
  successors: Object.freeze({
    version: 3,
    pick(model),              // Promise<{picks: [{key, destination?}]} | null>; never rejects; null = none (§12.13)
  }),
});
```

- `openDependencyStage` and `removeDependency` return Promises resolving
  to `{ ok, reason? }` and never throw.
- `ref.line` and `parentRef.line` are 0-based line indexes into the
  note's lines (the same indexing the editor and `findOwningTaskLine`
  use): the Depends-On line itself, or any line of the owning task
  block. Non-integer or out-of-range lines refuse with `invalid-ref` /
  `line-out-of-range`.
- `removeDependency` re-reads the dependent and refuses with a notice
  when it is stale, and refuses with `not-on-line` (never a silent `ok`)
  when the target is not on the dependent's line.
- `claimReviewWalkCompletion(editor)` is task-status-cycler's Ctrl+Enter
  hook. It synchronously returns `null` unless the cursor is on the PRE/POST
  row the review walk just landed on; otherwise it returns a Promise of
  `{ ok, reason? }` and never throws. See [freshness.md §6](freshness.md#6-review-ritual).
- `reviewWalk.capture(editor)` returns `null` when the cursor is not on the
  row the walk just landed on (callers behave normally), `{ busy: true }`
  while a review gesture is in flight or settling (callers swallow the key
  and write nothing), and otherwise a frozen origin holding the gesture
  lock. `reviewWalk.continue(origin, outcome)` advances the walk exactly
  once when the origin is current and the outcome resolves the row, shows
  `outcome.notice` exactly once either way, and settles the lock. An
  `outcome` of `null` settles without advancing. Every captured origin is
  settled exactly once on every path. Callers feature-detect
  `api.version >= 3` with `reviewWalk.version >= 1` and keep today's
  behavior otherwise.
- `notice.showUnblocked(model)` renders the shared successor-offer notice
  model (§12.5) as the Unblocked card (§12.6) and returns `true` when
  shown. The member is additive: the api stays `version: 3` and callers
  feature-detect `api.notice?.version >= 1`, falling back to a plain
  text notice when it is absent.
- `successors.pick(model)` opens the successor-offer picker (§12.13)
  and resolves `{picks}` or `null`. The member is additive: the api
  stays `version: 3` and callers feature-detect
  `api.successors?.version >= 1`. Without it the cycler lists offers as
  `not pulled in` and writes no links. A second call while one picker
  is open resolves `null`. The null-plugin variant (after unload)
  resolves `null`.
- Additive `quickRoll` v1 namespace: `keyLabel` is the recommended-roll
  key label (`Alt+P`), and `preview({ content | lines, line, tier })`
  synchronously returns the frozen preview `{ ok: true, kind, line,
  compact, detail }` or `{ ok: false, reason }`. `line` is a 0-based task
  line index; pass either note `content` or its `lines`, plus the review
  `tier`. PRE and POST checklist rows have no preview. The method never
  throws; a null plugin (after unload) returns
  `{ ok: false, reason: "unavailable" }`. This additive namespace leaves
  root `api.version` at 3; consumers feature-detect
  `api.quickRoll?.version >= 1` and keep today's behavior otherwise.
- Plugins never import each other's `main.js`. bob-ledger-tools
  feature-detects `api?.version >= 1`.
- Additive `inboxRoute` v1 namespace (nav 2.9.0+; `api.version` stays 3,
  consumers feature-detect `api.inboxRoute?.version >= 1`):
  `isInboxNote(path)` (sync, never throws: boolean),
  `prompt(request)` (Promise of `{ kind: "move", path, name } |
  { kind: "stay" } | { kind: "cancel" }`, never rejects),
  `commit(request)` (Promise of
  `{ ok, name, count, notice, handledRefs, reason? }`, never rejects),
  where `request` carries
  `{ editor, path, line, additionalTaskCount?, actionLabel, expected?,
  reservedBlockIds?, destinationPath? }`. The `line` in `commit` requests
  is the pre-write start line and serves only as a cursor hint: commit
  re-finds the routed tasks from `expected` by identity (block ID, else
  unique task text), wherever the action's write left them. This is not a
  contract break: the request and result shapes are unchanged. With a null
  plugin (after unload), `isInboxNote` returns false, `prompt` resolves
  `{ kind: "stay" }`, and `commit` resolves
  `{ ok: false, reason: "unavailable" }`. block-id-prompt's
  Ctrl+Shift+Enter routes through this namespace and falls back to
  today's behavior when it is absent.

Additive blocks v1 namespace (api.version stays 3; consumers feature-detect
api.blocks?.version >= 1):

- blocks.openStage(ref) opens the Blocks stage for the owning task. ref is
  { path, line }, where line is any line of the task block, its Depends-On
  line, or its BLOCKS line.
- blocks.removeDependent(ownerRef, target) removes dependent T through the
  Blocks writer. target is { path, blockId }.
- Both return Promises resolving to { ok, reason? } and never throw.
  The refusal set that ships is:
  - Both calls: invalid-ref, line-out-of-range, or note-not-open unless
    the active view is ref.path / ownerRef.path; no-owning-task when the
    line is not inside a task block.
  - openStage only: picker-not-opened (the Task Card refused the entry) and
    open-failed.
  - removeDependent only: not-a-dependent when T does not list the owner or
    the owner has no block id (it never silently succeeds); target-not-found
    when T's note cannot be read; the Depends-On parse reason of a malformed
    T line; the writer's own reason (`changed — reopen`, `guard`, or a
    planner reason such as `invalid-target` or `unexpected-preparation`);
    and remove-failed for an unexpected throw.
  - The wrapper: unexpected-result when a call resolves something that is
    not { ok }, and api-failed when a call throws.
- With a null plugin, both resolve { ok: false, reason: "unavailable" }.

## 10. Reader retirement and rollout

- **Child links are content.** Rust and navigation read dependency
  edges only from the managed Depends-On line. Existing child links
  remain untouched and are not promoted, reconciled, or folded into the
  line.
- **Compatibility output.** The `legacy_dependency_children` JSON key
  shipped pinned to zero in v0.4.0 for one release and was removed
  afterward; it no longer appears in hooks JSON output.
- **Chips and compat ship before any writer emits lines.** That is why
  `nav-model` depends on `chips` and `compat`.
- **Fleet before migration.** `fleet-rollout` installs everywhere
  before `vault-migrate`.
- **Retirement gate.** The readers were removed after the scheduled Mac
  hooks runner reported zero legacy children for at least one week.
  Project-blocking rollout is in §13.11.

## 11. Conformance vectors

Implementations copy the tables they need into their tests, citing the
section in a comment. `line` below is the candidate Depends-On line on
its own; `context` names what surrounds it. `verdict` is one of
`accept(n)` (a line with n targets), `empty` (label but no links),
`malformed`, or `not-a-line`. Project-dependency vectors (PDR, PDB,
PDL, PDG, PDC, PDF, PDT) live in §13. Unblock (`[unblocked::]`)
vectors (UB) live in [freshness.md §10b](freshness.md#10b-ub-unblocked-vectors).
BLOCKS parse, reconcile, write, and chip vectors (BK, BR, BW, BC) live
in §14. Managed-child-line vectors (MC) live in §11.8.

### 11.1 DP — parse vectors

| # | line | context | verdict |
| --- | --- | --- | --- |
| DP1 | `⛓️ **DEPENDS ON:** [[#^hospital-swarm]]` | first direct child of a `#task` | accept(1) |
| DP2 | `⛓️ **DEPENDS ON:** [[cash#^unemployment]]` | first direct child | accept(1) |
| DP3 | `⛓️ **DEPENDS ON:** [[money/cash#^unemployment]]` | first direct child, `cash.md` exists in two dirs | accept(1) |
| DP4 | `⛓️ **DEPENDS ON:** [[#^a]] • [[#^b]]` | first direct child | accept(2) |
| DP5 | `⛓️ **DEPENDS ON:** [[#^a\\|b • c]]` | alias contains `•`; never split on separators | accept(1) |
| DP6 | `⛓️ **DEPENDS ON:** ~~[[#^a]]~~` | first direct child | accept(1), canonicalise |
| DP7 | `⛓️ **DEPENDS ON:** ![[#^a]]` | first direct child | accept(1), canonicalise |
| DP8 | `🔗 **DEPENDS ON:** [[#^a]]` | legacy emoji | accept(1), canonicalise |
| DP9 | `**DEPENDS ON:** [[#^a]]` | emoji missing | accept(1), canonicalise |
| DP10 | `⛓️ **DEPENDENCIES:** [[#^a]]` | legacy label | accept(1), canonicalise |
| DP11 | `⛓ **DEPENDS ON:** [[#^a]]` | missing VS16 | accept(1), canonicalise |
| DP12 | `⛓️ **DEPENDS ON:** [[#^a]] · [[#^b]]` | `·` separator | accept(2), canonicalise |
| DP13 | `⛓️ **DEPENDS ON:** [[#^a]], [[#^b]]` | `,` separator | accept(2), canonicalise |
| DP14 | `⛓️ **DEPENDS ON:** [[#^a]] [[#^b]]` | whitespace separator | accept(2), canonicalise |
| DP15 | `⛓️ **DEPENDS ON:** [[#^a` | half-typed link | malformed |
| DP16 | `⛓️ **DEPENDS ON:** [[#^a]] needs review` | trailing prose | malformed |
| DP17 | `⛓️ **DEPENDS ON:**` | label only | empty (R9) |
| DP18 | `⛓️ **DEPENDS ON:** [[#^a]]` | inside fenced code | not-a-line |
| DP19 | `⛓️ **DEPENDS ON:** [[#^a]]` | grandchild (nested two levels) | not-a-line |
| DP20 | `⛓️ **DEPENDS ON:** [[#^a]]` | the line itself hangs directly off a Work Log entry (its parent is the entry, not a `#task`) | not-a-line |
| DP21 | `⛓️ **DEPENDS ON:** [[#^a]]` | third direct child, after two prose children | accept(1) |
| DP22 | `⛓️ **DEPENDS ON:** [[#^a\\|swarm]]` | aliased link | accept(1), canonicalise |
| DP23 | `⛓️ **DEPENDS ON:** [[note]]` | bare note link, no block id | malformed |
| DP24 | `🔗️ **DEPENDS ON:** [[#^a]]` | link emoji with VS16 | not-a-line |
| DP25 | `⛓️ **DEPENDS ON:** [[note#Heading]]` | heading link, no block id | malformed |
| DP26 | `⛓️ **DEPENDS ON:** • ,` | label followed only by separators | malformed |
| DP27 | `⛓️ **depends on:** [[#^a]]` | lowercase label | not-a-line |
| DP28 | `⛓️ **DEPENDS ON:** [[#^a]]` | no list marker | not-a-line |
| DP29 | `> - ⛓️ **DEPENDS ON:** [[#^a]]` | blockquoted line: every recogniser rejects it and no writer round-trips it | not-a-line |
| DP30 | `⛓️ **DEPENDS ON:** [[#^a]]` | first direct child of a `#task` which is itself nested under a Work Log entry (unlike DP20, the line's owner is a real task) | accept(1) |
| DP31 | `⛓️ **DEPENDS ON:** needs review` | prose-only line: the label is followed by prose with no link | malformed |

### 11.2 DW — write vectors

`→` separates before and after. `field` is the task line's
`[dependsOn::]` value (`—` means absent).

| # | operation | before | after |
| --- | --- | --- | --- |
| DW1 | create as first child | task with a `🗓️ **SCHEDULE LOG**` child, no line, field `—` | line inserted before the log child; field set |
| DW2 | create after Cancel Log | task with `❌ **CANCEL LOG**` (with dated entries) then a prose child | line inserted second, after the Cancel Log and its entries |
| DW3 | append | line `[[#^a]]`, field `id-a` | line `[[#^a]] • [[#^b]]`, field `id-a, id-b` |
| DW4 | remove the middle link | line `a • b • c` | line `a • c`, field drops `id-b` |
| DW5 | remove the last link | line `[[#^a]]`, field `id-a` | line deleted, field removed |
| DW6 | re-add moves to the end | line `a • b`, re-add `a` | line `b • a`, field `id-b, id-a` |
| DW7 | field order mirrors the line | line `b • a` | field `id-b, id-a` |
| DW8 | tab indent | parent indented with a tab | child line uses one deeper tab |
| DW9 | space indent | parent indented with two spaces | child line reuses the task's existing child indent |
| DW10 | CRLF preserved | note uses CRLF | inserted line uses CRLF |
| DW11 | no final newline preserved | note has no trailing newline | edit adds none |
| DW12 | same-note link form | target in the same note | `[[#^block-id]]` |
| DW13 | unique basename link form | target in `cash.md`, unique in the vault | `[[cash#^block-id]]`, no path |
| DW14 | ambiguous basename link form | `cash.md` exists in two dirs | `[[money/cash#^block-id]]` |
| DW15 | existing `[id::]` preferred | target has `[id:: custom]` and an encodable path | field uses `custom`, never rewritten |
| DW16 | unencodable path refused | target path has a space, target has no `[id::]` | write refused with a reason |
| DW17 | field placement | task line has `[fresh:: 2026-10-02]` and `^task-id` | `[dependsOn:: …]` lands right of `fresh`, before `^task-id`, `id` before `dependsOn` |
| DW18 | edit with child links outside the line | dependent has a managed line plus plain, embedded, and struck child links | line and field mirror only the managed line; child links stay unchanged |
| DW19 | canonicalise variants | any of DP6–DP14 | writer form with the same targets |
| DW20 | add over a same-note plain link | dependent's LINKS holds a plain entry for the new prerequisite | entry dropped in the same one-transaction commit; notice gains `· replaced the 🪢 link` |
| DW21 | add over a cross-note plain link | other task's LINKS holds a plain entry for the dependent | entry dropped by a follow-up after the commit; notice gains `· replaced the 🪢 link` |
| DW22 | malformed LINKS on the other note | other task's LINKS line is malformed | dependency still lands; entry left for reconcile with `· 🪢 link not removed (reconcile will fold it)` |

### 11.3 DR — reconcile vectors

Each vector names the rule under test. Vectors marked `warn` also
produce a `dependency_warnings` entry of the named kind.

| # | rule | situation | outcome |
| --- | --- | --- | --- |
| DR1 | R1 | well-formed line, two resolved open targets | field set to both ids in line order; warn-free |
| DR2 | R1 | well-formed line, one target missing `[id::]` | target gains `[id::]`; field set (`target_id`) |
| DR3 | R1 | well-formed line, field holds a stale third id | stale id dropped (`dependency_field_ids_dropped`), warn-free otherwise |
| DR4 | R2 | no line, field with two adoptable ids | canonical line written (`adopted_dependency_lines`) |
| DR5 | R2 | no line, field holds an id with no `^block-id` anywhere | id stays in the field; warn `unadoptable_dependency_id` |
| DR6 | R3 | link `[[old#^x]]` unresolvable; exactly one scanned task has block id `x` and an unaccounted field id | link rewritten to the shortest form (`healed_dependency_links`), then R1 |
| DR7 | R4 | link unresolvable and unhealable | link kept verbatim, never blocks; warn `unresolved_dependency_link` |
| DR8 | R4 | DR7's note, second run with the target still absent | unaccounted field ids kept as heal breadcrumbs |
| DR9 | R4 | DR8's note after the target is pasted back | link heals per R3 |
| DR10 | R5 | link resolves to a non-task block | link kept, not projected; warn `non_task_dependency` |
| DR11 | R6 | link points to its own task | not projected; warn `self_dependency` |
| DR12 | R7 | two tasks link to each other | both stay Blocked; warn `dependency_cycle` with the path |
| DR13 | R8 | no line or field; direct child `[[cash#^unemployment]]` | remains content; no edge or Blocked state |
| DR14 | R8 | line links to `a`, field also names `b`, with direct child `[[cash#^b]]` | field id for `b` is dropped; child remains content and does not block |
| DR15 | R8 | direct child `![[#^ref]]` reading embed | content, not an edge |
| DR16 | R9 | label-only line | line deleted, field removed (`line_removed`) |
| DR17 | R10 | half-typed line (DP15) | no change; warn `malformed_dependency_line` |
| DR18 | scope | closed (`[x]`) dependent with a stale line | untouched |
| DR19 | archive | link resolves into `done/` | id kept, never warned, never blocks |
| DR20 | R2 | field-only dependent with two adoptable ids and an unrelated child embed | adoption writes both field ids; child embed remains content |
| DR21 | edges | `#^ref` embed under a Pomodoro root | not a promotion edge |
| DR22 | idempotence | second run over a reconciled vault | zero changes |

### 11.4 DK — ranking vectors

Abstract candidates, in canonical order:

| key | text | route | blockId | section |
| --- | --- | --- | --- | --- |
| A | File for unemployment | cash | unemployment | Money |
| B | Call unemployment office | cash | — | Money |
| C | Dispute North Face jacket | cash | — | — |
| D | Launch swarm to find hospital | body | hospital-swarm | Health |
| E | Run e2e on sase-8v | sase_bug_bash | e2e-sase-8v | Bugs |

Each query's terms all match (AND); a term scores its best tier over
description, `route:blockId`, block id, route, and section (3 / 2 / 1 /
0); scores sum; ties keep canonical order; an empty query keeps
canonical order. `rank` in `src/native/capture_link_tasks.rs` runs
these vectors verbatim.

| # | query | result | exercises |
| --- | --- | --- | --- |
| DK1 | `unemp` | A, B | field prefix (3) outranks word prefix (2) |
| DK2 | `cash:un` | A | `route:blockId` field prefix |
| DK3 | `face` | C | word prefix (2) |
| DK4 | `pit` | D | substring (1) inside `hospital` |
| DK5 | `uof` | B, C, D | in-order subsequence (0); ties keep canonical order |
| DK6 | `e2e` | E | block-id field prefix (3) |
| DK7 | `cash unemp` | A, B | AND across terms; 3+3 outranks 3+2 |
| DK8 | _(empty)_ | A, B, C, D, E | empty query keeps canonical order |

### 11.5 DC — chip model vectors

`lookup` maps `(path, blockId)` to a task or to nothing. `noteLabel`
is `↗ note` for a cross-note target, else absent. Text cuts at about
40 characters.

| # | target | chips | summary |
| --- | --- | --- | --- |
| DC1 | open Todo | `○` coloured Todo, full text | `waiting on 1` |
| DC2 | Next | `*` coloured Next | `waiting on 1` |
| DC3 | In Progress | `/` coloured In Progress | `waiting on 1` |
| DC4 | Blocked | `?` coloured Blocked | `waiting on 1` |
| DC5 | Done | `✓`, dimmed, struck text | `✓ all clear` (with DC1 also present: `waiting on 1`) |
| DC6 | Cancelled | muted `✕`, visibly different from Done | per remaining open count |
| DC7 | missing `(path, blockId)` | dashed, `⚠ ^id not found` | never blocks, never counts as waiting |
| DC8 | resolves to a non-task block | `⚠ not a task` | never blocks, never counts as waiting |
| DC9 | cross-note target | chip plus `↗ sase_bug_bash` | `waiting on N` |
| DC10 | four Done targets | `✓×4` collapsed | `✓ all clear` |
| DC11 | no open targets, one Done | `✓` chip | `✓ all clear` |
| DC12 | 60-character description | text cut at about 40 characters, full text in the tooltip | `waiting on 1` |
| DC13 | live prerequisite plus stamped twins in two `_conflicts/` copies | one live chip | `waiting on 1` |

### 11.6 SL — successor-link vectors

Outcomes of the shared successor-offer rule (§12). A row that expects a
link means the task is **offered** and **linked when picked**. Tests
pass a select-all selection unless a row says otherwise. Rust tests run
them through capture (`!` and close); cycler tests run them through the
pure helpers. New offer-only cases live in the SO table (§12.12).

| # | Situation | Outcome |
| --- | --- | --- |
| SL1 | P linked in the running entry; D `[?]` depends only on P | offered (`hand_off`); when picked, link right after P's bullet subtree; D `[?]`→`[*]`; `unblocked_by: [P]` |
| SL2 | P linked in queued FIX while BOB runs; `!` retirement moves P's struck link into BOB | when picked, D at P's vacated FIX position; FIX not removed as empty |
| SL3 | D also depends on open Q | no offer; `still_blocked{waits_on, 1}`; D stays `[?]` |
| SL4 | D's only remaining blocker is a future `scheduled` | no offer; `still_blocked{scheduled}`; schedule untouched |
| SL5 | D already has a live link under another open entry | no offer (`already_planned`); `[?]`→`[*]`; existing link not moved |
| SL6 | D's only links today are struck or under closed entries | offered as in SL1 |
| SL7 | `x!` closes BOB; nothing carried; FIX follows | when picked, `- [ ] () — BOB` created right after BOB holding only D; `entry_created`, `next_up`; `next_pomodoro` names it |
| SL8 | `x` close with carried links; an embed P completes | when picked, D appended after the carried lines in the continuation |
| SL9 | P has no live link today | offered at the implicit destination (today's single open timed entry, else the first open entry). Two open timed entries, no day file, no `## Pomodoros`, or no open entry → recover, `no_destination`, no offer |
| SL10 | D has no `^block-id` | when picked, ` ^<mint>` appended (SB rule); `block_id_created: true`; `block_id` is the mint. Unpicked rows never mint |
| SL11 | D is `^prj` / carries `#hide` | recover only; `project_task` / `hidden` (except §12.10) |
| SL12 | One gesture closes P1 and P2; D depends on both | offered once; when picked, linked after the earlier anchor; `unblocked_by: [P1, P2]` |
| SL13 | Chain P → D → E | D offered; E untouched and not reported (picking D never completes D) |
| SL14 | D's basename is ambiguous | when picked, `[[dir/note#^id]]` |
| SL15 | D is a stale `[ ]` whose only prerequisite was P | offered even if status is unchanged; when picked, `[ ]`→`[*]` |
| SL16 | No task in C carries `[id::]` | gate: no lookup, no extra reads; empty arrays; `checked` |
| SL17 | Six successors from one gesture | **retired.** The breaker is deleted; all six are offered with nothing pre-checked (SO2) |
| SL18 | `plan.link_unblocked: false` | recovery to derived rank; no offers, links, or mints; `disabled` |
| SL19 | The same close re-applied (already Done) / a double press | no writes, no rows |
| SL20 | Draft `!P` then `!D` | the first item's offer for D is dropped (net) |
| SL21 | Cancel, reopen, raw checkbox, hooks run, `x*` park | never offer dependency/project/keep-moving rows; `x*` may offer relation rows (§12.18) |
| SL22 | Ctrl+Enter on a Depends-On line | unchanged (nothing) |
| SL23 | P closes as a subtask of an embedded root R planned today | P anchors at R's link (`inherit`) |
| SL24 | Close creates no continuation; a later open entry named BOB exists | when picked, D appended to that BOB entry; `entry_created: false` |
| SL25 | D already `[*]` and already planned | nothing written, no row |
| SL26 | D lives in an inbox file | offered; when picked, linked; `inbox: true` |
| SL27 | `x~K` drops D's link in the same close that completes P | D's offer is removed (`already_planned`); recovers to `[ ]` |
| SL28 | D lives in today's day file | when picked, the link names the note (`[[20261009#^id]]`), never `[[#^id]]` |

### 11.7 SB — successor block-ID vectors

Each row feeds the raw task line through the successor mint pipeline —
the body after the status box, cleaned with the default `#task` global
filter — then through `mint_block_id` with the note's used IDs
(`src/native/capture_block_ids.rs`,
`successor_mints_follow_the_pinned_vectors`).

| # | raw task line | used IDs in the note | mint |
| --- | --- | --- | --- |
| SB1 | `- [?] #task Renew the library books` | — | `renew-library-books` |
| SB2 | `- [?] #task Fix apollo machine` | — | `fix-apollo-machine` |
| SB3 | ``- [?] #task Add support for new `%hold` directive`` | — | `hold-directive` |
| SB4 | `- [?] #task Review [[sase#^fix-apollo\|apollo fix]] notes` | — | `apollo-fix` |
| SB5 | `- [?] #task Book flights [scheduled:: 2026-10-13] #task` | — | `book-flights` |
| SB6 | `- [?] #task Book flights [scheduled:: 2026-10-13] #task` | `book-flights` | `book-flights-2` |
| SB7 | `- [?] #task Fix it` | `fix`, `fix-2` … `fix-9` | `task` |
| SB8 | `- [?] #task é🚀` | — | `task` |
| SB9 | `- [?] #task é🚀` | `task`, `task-2` | `task-3` |

SB1 is plain prose. SB2 keeps the content verb `fix` in the first
suggestion. SB3 drops the `add support for` lead-in and filler `new`,
then mints the first two content words; the backticked phrase is a later
suggestion. SB4 reduces the wikilink to its alias, drops the leading
`review` verb (four-plus content words) and trailing `notes`, and mints
`apollo-fix`. SB5
strips the inline field and both `#task` tags. SB6 takes the `-2`
suffix on collision. SB7 falls back to `task` when every suggestion and
every `-2`…`-9` suffix is taken. SB8 falls back on non-ASCII text with
no words. SB9 walks the `task-N` fallback past taken IDs.

### 11.8 MC — managed child lines

Outcomes of the registry in §2.4. Copy these into every engine's
tests.

| # | situation | outcome |
| --- | --- | --- |
| MC1 | a task nested under an open Pomodoro entry has a BLOCKS line | no Task Link: no promotion, consumption, successor anchor, plan-budget link, completable sighting, or close / cleanup target (Rust and JS) |
| MC2 | the same with a Depends-On line | same (fixes the latent miscount) |
| MC3 | `🧱 **BLOCKS:** ![[#^d]]` under T; T closes by capture `x` or Ctrl+Enter | D is never closed (tree close skips both lines) |
| MC4 | T closes or reopens elsewhere | cycler strike/restore never touches a BLOCKS line |
| MC5 | Ctrl+Shift+Enter on a BLOCKS line | refused with the generated-line notice |
| MC7 | section titles, Schedule / Cancel / Work / Rotten Log, and legacy Sub-projects recognisers | never claim a BLOCKS line; the BLOCKS parser never claims theirs |
| MC8 | `bob projects sync` on `^prj` with Depends-On, BLOCKS, and a legacy Sub-projects row | sync retires the legacy row into the separate catalog; it writes no marker child |
| MC9 | `bob task archive` of a closed T with a frozen `[[#^d]]` | link qualified to `[[note#^d]]` |
| MC10 | a task under an open Pomodoro entry has LINKS / LINKED FROM lines | no Task Link effects: promotion, consumption, successor anchor, plan budget, completable sighting, close / cleanup (Rust and JS) |
| MC11 | `🪢 **LINKS:** ![[#^t]]` under S; S closes via capture `x` or Ctrl+Enter | T never closed (tree close skips relation lines) |
| MC12 | T closes or reopens elsewhere | strike / restore never touches relation lines |
| MC13 | Ctrl+Shift+Enter on either line | refused with the [task-relations.md](task-relations.md#9-gestures-on-relation-lines) §9 notices |
| MC14 | Ctrl+Enter / Alt+] on a link in either line | acts on the linked task root-only, without reformatting the bullet |
| MC15 | section-title, Schedule / Cancel / Work / Rotten Log, legacy Sub-projects, Depends-On, and BLOCKS recognisers | never claim relation lines; relation parsers never claim theirs |
| MC16 | `bob projects sync`; nav project conversion | catalog is separate from relation lines; sync retires the legacy Sub-projects row, and conversion keeps LINKS with its task and drops LINKED FROM |
| MC17 | `bob task archive`, `bob task move`, Ctrl+Shift+M | relation-line links rebased; LINKS moves with its task; never two LINKS lines |
| MC18 | a task with a `🥀 **ROTTEN LOG**` under an open Pomodoro entry | never a Task Link or section: no promotion, consumption, successor anchor, plan-budget link, completable sighting, or close / cleanup target (Rust and JS) |
| MC19 | section-title, Schedule / Cancel / Work Log, legacy Sub-projects, Depends-On, BLOCKS, and LINKS/LINKED FROM recognisers on a Rotten Log | never claim it; the Rotten Log parser never claims their lines |
| MC20 | `bob randomize` / `bob task reroll` on a task with only a Work Log or only a Rotten Log | never files a schedule entry under it: creates a Schedule Log as the last direct child |
| MC21 | nav project conversion carrying a `^prj` task with a Rotten Log | carries the log with the task as a log, not a task |
| MC22 | a task nested under an open Pomodoro entry has a MOVED line | no Task Link: no promotion, consumption, successor anchor, plan-budget link, completable sighting, or close / cleanup target (Rust and JS) |
| MC23 | `🧱 **MOVED:** [[#^d]] → [[#^t]]` under S; S closes by capture `x` or Ctrl+Enter | D is never closed (tree close skips it) |
| MC24 | S closes or reopens elsewhere | cycler strike/restore never touches a MOVED line |
| MC25 | Ctrl+Shift+Enter on a MOVED line | refused with `🧱 MOVED is a record of a closing label · it changes no dependencies` |
| MC26 | section titles, Schedule / Cancel / Work / Rotten Log, legacy Sub-projects, Depends-On, BLOCKS, and LINKS/LINKED FROM recognisers | never claim a MOVED line; the MOVED parser never claims theirs |
| MC27 | `bob task archive` of a closed S with a frozen `🧱 **MOVED:** [[#^d]] → [[#^t]]` | both links qualified like any managed line |
| MC28 | Ctrl+Enter / Alt+] on a link in a MOVED line | acts on the linked task root-only, without reformatting the bullet |
| MC29 | `bob task archive`, `bob task move`, Ctrl+Shift+M | MOVED-line links rebased; the line moves with its task; never two MOVED lines from the move itself |

## 12. Successor offers

When a Bob close gesture completes a task, every managed Done recovery
still runs immediately: Blocked → Ready (derived rank),
`#prj_is_blocked` stripped, `[unblocked::]` written per
[freshness.md §5](freshness.md#5-who-stamps)'s WRITE rule, and `#hide`
removed from an emptied project's `^prj` — whether or not anything is
picked. What used to be auto-linked becomes a **successor offer**. One
gesture produces one offer set. Only picked offers are linked, raised
to Next, and stamped fresh. Picking nothing never undoes an unblock;
the NEW and TICKLER review tiers resurface unpicked work.

- **Gesture.** One Obsidian Ctrl+Enter, or one capture **item**. A
  multi-item draft is several gestures, planned in order against the
  staged batch. A batch gesture (Pomodoro line, counted Alt+],
  multi-item capture draft) gets **one** picker over the union of its
  offers.
- **Predecessor (P).** A task this gesture moved from open to Done. That
  covers the root and every embedded subtask closed with it.
- **Requirements.** A closing set with Pending [task requirements](task-requirements.md)
  opens one requirements group per owner, placed first on the card (§12.25 there).
- **Offer (D).** A task this gesture fully unblocked that would have
  been auto-linked under the old successor-link rule, plus every
  available open resident of a project whose `^prj` this gesture
  recovered, plus each §12.10 pull-in, plus — for capture's sealed
  `@route:id@` — each eligible open task of the project note that capture
  creates (trigger `project_created`, §12.5), plus every §12.15
  keep-moving offer (trigger `last_planned`), plus each source reached
  by a configured successor relation to an event target (§12.18), plus
  each resident offered by a lone `@route` note pull (trigger
  `note_pull`, §12.20). A note-pull offer has no predecessor. One row per
  task identity.
- **Pick / selection.** The input that chooses which offers to link.
  Nothing is pre-checked. ↵ applies the marked rows, or the highlighted
  row when none are marked; Esc means none.
- **Groups.** `hand_off` (direct dependents), `project` (residents of an
  unblocked project, or of a project note capture just created),
  `project_finished` (§12.10 pull-ins), `keep_moving` (§12.15
  keep-moving offers from a leaf project's last planned task), and
  `relation` (§12.18 successor-label edges), and `note_pull` (§12.20
  offers requested by a lone `@route`).
- **Destination.** Where a picked link is inserted. Hand-offs and
  pull-ins use the §12.3 anchor (slot / closing / inherit). Project
  residents use the earliest anchor among `preds(R)` (the tasks that
  unblocked R; in closing mode the closing target), falling back to the
  implicit destination. An unplanned predecessor uses the implicit
  destination. Note-pull rows have no anchor and use typed placement
  (§12.20).
- **Offer key.** Opaque, stable identity string (§12.2 KEYS).
- **Anchor.** Where a predecessor was planned today. It is read from
  today's day text **before** this gesture strikes or moves anything.
- **Successor link.** The plain Task Link bullet inserted for a **picked**
  offer, for example `\t- [[sase#^relaunch-agents]]`. It is never an
  embed and never annotated.
- **Live link.** An unstruck Task Link sub-bullet (plain, embed, or
  `#`-deferred; 🍅 markers ignored) under an **open** `[ ]` entry of
  today's day file's `## Pomodoros` section. Struck links and links
  under closed entries are history, not plans.

The Obsidian picker API is §12.13. CLI selection (`-p, --pull-in`) is
§12.14. SO vectors are §12.12.

### 12.1 Trigger

Completion-triggered successor offers are planned inside these **managed
Done** gestures, and only when they **complete** a task. The lone-`@route`
note pull in the trigger table is the explicit non-completion request that
also uses this offer protocol. A picker appears only when an offer set is
non-empty. `bob capture` **never prompts and never auto-links**: without a
pick flag it reports numbered offers without writing them.

| Gesture | Where |
| --- | --- |
| Ctrl+Enter on a Task Link (plain or embed) under any Pomodoro, on the task line in its own note, or through the fallback link branch | task-status-cycler |
| Ctrl+Enter on a Pomodoro line (its closed embeds) | task-status-cycler |
| nav's PRE/POST walk Ctrl+Enter (`completeTaskAtCursor`) | task-status-cycler + nav |
| `bob capture '!note:id'` | bob-cli |
| `bob capture` closes that complete links: `x` with embeds, `x!M`, `x!`, `^route:id=x…` | bob-cli |
| complete-label commit (`~` / `~~` or nav Links / Linked-from with a `relations.complete_labels` label) | bob-cli / bob-navigation-hotkeys |
| Alt+] / Alt+[ status cycling into Done | task-status-cycler |
| `bob capture '<text> @route:id@'` — a sealed project note. This is the one trigger that completes nothing: the project's creation is the gesture, and its rows say `trigger: "project_created"` | bob-cli |
| `bob capture '@route'` — a lone task-list header with no bullets or other text; the explicit request completes nothing and offers that note's eligible residents as `note_pull` | bob-cli |

The same complete gestures produce project offers and project-finished
pull-in offers (§12.10). Every managed Done row above also runs the
keep-moving trigger (§12.15 K1–K8): when it closes the task behind a
leaf project's last live Task Link today, that project's ready tasks
are offered as `keep_moving` rows. Cancel and the other exclusions
below stay unchanged.

Promotion is not a Done gesture, but nav's Create project note from task offers
the new project's open tasks with the same picker, KEYS, and PICK rule. Only
the trigger, the anchor, and consumption differ — see
[Promotion successors](projects.md#promotion-successors).

Capture's `@route:id@` is promotion at birth: it creates the project note
and offers the open tasks it just rendered, with the same numbering, keys,
and `-p` selection. There is no predecessor and no live link to take over,
so `unblocked_by` names the new `^prj`, destinations come from the normal
type and `#name` placement (§12.3's slot and closing anchors do not apply),
and a pick is written exactly like an authored ` :<id>` project-note bullet,
which [stamps it fresh](freshness.md#today-links). See
[Offer a new project's tasks](capture.md#offer-a-new-projects-tasks).

It **never** prompts, offers, or links on any of the following:

- cancel (the nav Space cancel, Alt+[ into Cancelled);
- reopen;
- raw checkbox clicks;
- `bob task reconcile` / hooks;
- `x*` parks; it offers relation successors only (§12.18);
- `@route+id!` unlinking a Pending `[/]` task; it offers relation
  successors only, at the removed-link slot (§12.18);
- Ctrl+Enter on a Depends-On line.

Cancels still recover dependents exactly as today. Cancel never offers
or links a successor or a pull-in; it still un-hides an emptied
project's `^prj` (surfaces only, §12.10).

Parking with `x*` is not a managed Done gesture. It may offer relation
successors for the parked task (§12.18); dependency, project,
project-finished, and keep-moving offers still do not run. Capture
`@route+id!` unlinking a Pending task is the same kind of parked event
and uses T's first removed-link slot.

### 12.2 Rule

One definition, two engines (Rust capture and the JS cycler):

```text
C        = tasks this gesture moved open → Done (roots + closed embedded subtasks),
           read from the staged post-close text
GATE     : if no c ∈ C carries an [id::] field → skip the dependents lookup and extra
           vault reads. unblocked_check = "checked". Project pull-in (§12.10) and
           PROJECT OFFERS still run from the staged text of C's notes.
match(c) = c's [id::] value

ANCHORS (computed on today's day text BEFORE this gesture's strikes, moves, or retirement,
         but AFTER any explicit link step of the same item, e.g. ^route:id=x…)
  closing    : c's link sits under the Pomodoro this gesture closes
  slot(E, b) : else the first live link to c in ledger order, under open entry E
               (b = that bullet)
  inherit    : a closed subtask with no live link of its own takes its root's anchor
  none       : otherwise (no today day file, no ## Pomodoros, or not planned today)

IMPLICIT DESTINATION = today's single open timed entry, else the first open entry
           in document order (the same resolution as the plain `@route:id`
           Ensure-Next form). Fails when there is no day file, no ## Pomodoros,
           no open entry, or several open timed entries.

CANDIDATES = open tasks D (status type Todo/InProgress/OnHold: ' ', '?', '*', '/'),
             outside done/, whose [dependsOn::] contains match(c) for some c ∈ C

FOR EACH D, in this order:
  post_open = D's open prerequisites in the staged post-close snapshot
              (exactly task_dependency_states)
  1. post_open ≠ ∅                → still_blocked{reason: waits_on, waits_on: |post_open|}
  2. D.scheduled > today          → still_blocked{reason: scheduled, scheduled}
  3. D is a resident of a still-blocked project
                                  → still_blocked{reason: project}  (PDC1; D stays [?])
  4. D's block id is prj          → recover; not_linked: project_task
                                    (except §12.10: a ^prj of an emptied
                                    project is a project_finished offer,
                                    not project_task)
  5. D carries #hide              → recover; not_linked: hidden
  6. D had a live link before this gesture
                                  → recover; not_linked: already_planned
  7. no predecessor of D in C has an anchor
                                  → OFFER at IMPLICIT DESTINATION, group hand_off;
                                    if implicit resolution fails → recover;
                                    not_linked: no_destination; no offer
  8. plan.link_unblocked is false → recover; not_linked: disabled; no offers
                                    (the config keeps its boolean spelling;
                                    true, the default, now means "offer")
  9. cancelled close (cycler)     → recover only; never offer
 10. otherwise                    → OFFER, group hand_off, destination = the
                                    earliest (ledger order) §12.3 anchor among
                                    D's predecessors in C

PROJECT OFFERS: when a `^prj` R recovers (step 4) and R has no own or
           inherited reason left, enumerate every **open resident T of
           N** (`[?]` or `[ ]`, including `#ref` and inbox tasks) on
           the staged post-gesture text:
           - own open prerequisite or future date → still blocked: a
             muted, unselectable row with its reason (PDC3);
           - `#hide` → recover only, folded into a count line;
           - live-linked today → recover to derived rank, folded into
             a count line;
           - otherwise → recover **and** offer, group project.
           R itself is the **group header, not a choice**, when N still
           has open work. Descendant (sub-)projects are untouched
           (`close_recovers_subprojects = no`, PDC5); the group shows
           one muted line counting N's open sub-projects from R's
           `## Projects` catalog, falling back to the legacy marker when
           absent ("N sub-projects stay blocked until the next reconcile").
           Residents still lose
           `#prj_is_blocked` immediately. Unpicked recoveries receive
           `[unblocked::]` when freshness.md §5's WRITE rule applies.
           Resident destination = earliest_anchor(preds(R)), falling
           back to IMPLICIT DESTINATION.
DEDUP    : one row per task identity; causes are merged. A resident
           that is also a direct dependent appears once, in hand_off.
           Priority is hand_off > relation > project > project_finished > keep_moving
           (§12.15). A relation reason is retained on a surviving row
           from another group. In a multi-item capture draft, a later item that links,
           completes, re-blocks, or explicitly drops (`x~K`) a task
           removes its offer; a later item that adds open work to N
           removes N's project_finished offer; a later item that links
           any open task of N, or closes R, drops N's whole keep_moving
           group (§12.15, KM21).
           For note pulls, one row per key per draft: the earliest item
           that offers a key owns it, and later note pulls omit that
           duplicate. A later `!` close can make a task newly offerable.
ORDER    : offers by group (hand_off, relation, project, then
           project_finished, then keep_moving, then note_pull), then anchor ledger position,
           then note path, then line. Relation groups sort by event-target
           anchor position, target note path, then target line; rows within
           each relation group sort Next → Ready, then note path and line.
           Within keep_moving, rows sort by
           anchor ledger position, then note path, then lane pull order
           (Pending → Next → Ready), then line (§12.15). Note-pull groups
           sort after every other group, then by draft item order; rows sort
           by Pending → Next → Ready, then source line (§12.20).
BREAKER  : deleted. No replacement cap. SL17, PP15, and the breaker
           notice tests are retired. Keep the unrelated
           embedded-completion safeguards (25 levels / 250 targets).
KEYS     : row with a block ID → `<note_path>#^<block_id>`;
           otherwise → `<note_path>@<first 8 hex of SHA-256 of
           note_tasks::clean_description>`, and the k-th (k ≥ 2) row
           in the same note with the same digest, in document order,
           gets a `~k` suffix. Rust pins this format (the Mac and the
           CLI round-trip it). The cycler may use any deterministic
           synchronous digest in the same shape; it must never key by
           line number.
SELECTION: an input to each engine's existing single write pass
           (plan → choose → apply). Unpicked offers recover with
           not_linked: not_selected. Nothing is pre-checked.
recover  : '?' → derived rank on the POST-gesture day text: '*' if D has a live link
           there, else ' '. ' ', '*', '/' are unchanged.
PICK     : '?' or ' ' → '*'; '*' and '/' are unchanged. Mint a missing ^block-id,
           stamp [fresh:: today] (clearing [unblocked::] and [keeps::]), then
           insert the successor link (Placement). Unpicked rows never mint.
```

- **Identity.** Matching uses only c's `[id::]` value. That is the one
  identity under which `task_dependency_states` resolves blocking: its
  identity map is built from explicit `[id::]` fields. A dependent that
  names only the canonical `note__block-id` of a target **without**
  `[id::]` was never blocked by that target under the derived rule, so
  it cannot be "unblocked" by closing it. The hooks heal that rare stale
  case on their next run, because they write the target's `[id::]`.
  - This drops the canonical-id match the Rust `!` recovery uses today.
    The JS cycler already matches only `[id::]` values.
  - The gate is therefore exact: about 96% of open tasks carry no
    `[id::]`, and closing one of them can never unblock anyone.
- **Graph transition, not checkbox.** Eligibility depends on `post_open`
  and on D depending on something this gesture closed. Every c in C was
  open before the gesture, so "pre_open ∩ C ≠ ∅" holds automatically. A
  stale `[ ]` dependent therefore qualifies (SL15), and a `[?]` with
  another open prerequisite never does.
- **The already-planned baseline** is the day text **before** the
  gesture. Three consequences:
  - A dependent whose link this same close carries forward stays planned
    and is not offered.
  - A dependent whose link this same close **drops** (`x~K`) is never
    re-offered. The drop wins, and the dependent recovers to Ready.
  - The recovered rank is derived from the **post**-gesture text,
    because that is what the hooks will see.
- **Rows report what the gesture did.** An offered task appears in
  `unblocked[]` even when its status did not change (a stale `[ ]`
  resident). An already-Next dependent that is already planned produces
  no row. `still_blocked[]` lists every open dependent of C that stays
  blocked, plus muted still-blocked project residents (with their
  `project`).
- **No recursion.** Picking D is not completing D, so D's own dependents
  wait (SL13).
- **No minting for unpicked rows.** A picked row that became Blocked or
  was linked meanwhile is refused per row and never satisfied by
  linking its prerequisites instead.
- **No managed-line guard in v1.** The field is the single identity,
  exactly as recovery and the hooks use it. Staleness is the same window
  Blocked derivation already has.

### 12.3 Anchors and placement

Placement runs only for **picked** offers. The inserted line is always
`<indent>- <link>`. The indent is the anchor bullet's indent for slot
anchors, and one tab for entry children (including implicit-destination
inserts). Nothing else goes on the line: prose would stop it counting
as a Task Link. A lone `\t- ` stub is replaced.

**Implicit destination.** When no predecessor of D in C has an anchor
(step 7), or when a project resident's `earliest_anchor(preds(R))` is
empty, the destination is today's single open timed entry, else the
first open entry in document order — the same resolution as the plain
`@route:id` Ensure-Next form. If that resolution fails (no day file, no
`## Pomodoros`, no open entry, or several open timed entries) the task
recovers with `not_linked: no_destination` and is not offered.
`destination.entry_role` is `"implicit"`; `fallback` is true when this
path was used because no §12.3 anchor existed.

**Resident destination.** A project-group offer's destination is the
earliest (ledger order) anchor among `preds(R)` — the tasks that
unblocked R; in closing mode the closing target — falling back to the
implicit destination.

**Slot anchors** (`slot(E, b)`): insert immediately after bullet `b`'s
subtree (`b` plus its deeper-indented children), in successor order.

- **Rust (`!`).** Insert **before** retirement runs. Retirement then
  strikes `b` in place, or moves `b`'s subtree into the running entry,
  while the successor stays at the vacated position in E. Because E
  still has a child, it is never removed as an emptied placeholder
  (SL2).
- **Obsidian.** Insert before the cycler strikes the cursor link. The
  insertion is below the cursor line, so the strike target is
  unaffected.

**Closing anchors.** The target entry is the first that applies:

1. the continuation this close created (`next_pomodoro.created`);
2. else the first open entry **after** the closed one with the same
   non-empty name;
3. else a new placeholder, `- [ ] () — NAME` (or `- [ ] ()` when the
   closed entry was unnamed). It goes directly below the closed entry.
   Picked successors count as carried.

Picked successors are appended after the target's existing children; a
lone `\t- ` stub is replaced. Implicit-destination inserts are entry
children (one tab, after existing children, replacing a lone stub).
`link.entry_created` is true when the entry did not exist before this
gesture, in case 1 or 3.

**Next up.** `link.next_up` is true when, after the gesture, the target
entry is the first open untimed placeholder in the ledger: the one a
bare `=` would start. A created continuation becomes next up, exactly
like carried work today — except a MEET continuation a close placed
last, which sits after other planned work and is not next up. The notice always says so, so it is never a
surprise.

### 12.4 Writes

Each gesture makes one write set: one staged batch in capture, one
planned pass in Obsidian (plan → choose → apply). Selection is an
**input** to that pass. Each picked offer behaves like a manual link
(Ctrl+Shift+Enter):

- **Picked row's note.** Status `' '`/`'?'` → `'*'` (`'*'` and `'/'`
  unchanged; a Pending task is never demoted). Mint a missing
  `^block-id` (existing deterministic mint, below). Strip
  `#prj_is_blocked`. Stamp `[fresh:: today]`, clearing `[unblocked::]`
  and `[keeps::]` (Rust `freshness::placement::stamp_fresh`; JS
  `applyFreshStampLine` + `getFreshnessStampLine`). Removing
  whole-token `#hide` from a pulled-in `^prj` is unconditional
  (§12.10), picked or not. `#hidden` and `#hideaway` stay.
- **Unpicked row's note.** Recovers exactly as today's recover rule
  (including the `[unblocked::]` WRITE rule) and reports
  `not_linked: not_selected`. **No mint.** Status follows `recover`.
- **Day file.** Picked successor bullets are inserted, plus the created
  placeholder when one is needed. Unpicked offers insert nothing.
- **Freshness.** Picked rows stamp like a manual link. Unpicked
  recoveries never stamp; they keep the WRITE rule
  ([freshness.md §5](freshness.md#5-who-stamps)). An unpicked Ready
  recovery can still surface as TICKLER tomorrow. The one exception to
  "picked rows stamp" is a `project_created` pick: the task was created
  by the same capture, creation never stamps, so it gets no
  `[fresh::]`. Its picked write is the authored ` :<id>` project-note
  write (Next, or `[?]` under a resolved schedule; ID minted when
  missing), not the manual-link write above.
- **Schedule.** Never touched: no `scheduled` change and no Schedule Log
  line. Eligible offers have no future date by definition.
- **Fields.** No `[id::]` / `[dependsOn::]` writes; the hooks own those.
- **Do not call `plan_task_link`** (Rust) or block-id-prompt's
  `planTargetTaskUpdate`: both stamp freshness **and** retire
  schedules. Picks stamp freshness through `stamp_fresh` /
  `applyFreshStampLine` and never retire a schedule. Use the
  lower-level status writer (`set_task_line_status`) and the placement
  helper.

**Block-ID minting.** Minting runs only for picked offers. `mint(D)` is
the first entry of bob's
`capture_block_ids::suggest_ids_with_used(description, '^', used)`.

- `description` is `note_tasks::clean_description` of D's body: the
  trailing block ID, inline fields, and the Tasks global filter are
  removed, and whitespace is collapsed.
- `used` is every block ID in D's note (staged text), plus IDs this
  gesture already minted in that note.
- When the suggester returns nothing, mint `task`, `task-2`,
  `task-3`… (first free), via `capture_block_ids::mint_block_id`.
- The ID is deterministic and readable. Capture and Ctrl+Enter mint
  byte-identical IDs; §11.7 SB vectors pin both.

**Link form.** Same rules as dependency links (§3):

1. `[[basename#^id]]` when the basename is unique;
2. otherwise `[[dir/note#^id]]`.

The one exception: a successor that lives in the day file itself still
names the note (`[[20261009#^id]]`), never the bare `[[#^id]]`. Rust
uses `task_dependencies::format::canonical_link` with the same
`NoteIndex` capture uses for `&` dependency links. That index covers
every eligible Markdown note the discovery walks — task-bearing or
prose-only, including untyped vault-root files, nested folders, ref notes,
terminal projects, daily notes, hidden tasks, and
completed/cancelled/archive history, excluding dot-directories,
`_templates`, `_generated`, `_conflicts`, and the other
always-excluded names — unioned with the batch's staged `.md` files.
The JS port counts the same set without reading note bodies.

### 12.5 Reporting model

Capture results are unversioned: they carry no `schema_version`. The
successor fields are additive. With the same initial vault state and
selection (including `--pull-in`), dry runs plan the same successor changes
as real runs; `dry_run` and preview messages differ. JSON omits `not_linked`
when the row was linked; clients must not expect `"not_linked": null`.
`breaker` and `not_planned_today` are never emitted again (clients keep their copy
for older bobs). CLI selection is `-p, --pull-in` (§12.14).

Offer-close support is additive. A supported response includes
`pull_in.close: {"supported": true}` and adds a `close` descriptor to each
offer row. An older response omits both fields. Each descriptor is
`{complete: boolean, cancel: boolean, why?: string,
complete_consequence?: string, cancel_consequence?: string,
scope_note?: string, cancel_scope_note?: string, unblocks: integer}`: the booleans report the two
independently supported actions, `why` is Bob-authored human refusal copy,
`complete_consequence` / `cancel_consequence` are the single-row consequence
sentences including any `· unblocks …` and tickler suffixes, `scope_note`
explains open work left after Done, `cancel_scope_note` explains scope after
Cancel (including the work a project cancel takes with it), and `unblocks`
counts dependents the close would recover. Machine refusal classification
(`new_task`, `recurring`, `muted`, `status`, `changed_identity`) stays in
`OfferCloseRefusal` and is never inferred by matching display text.
Descriptors never authorize a presenter to infer eligibility.

Both `task_complete` and `pomodoro_close` objects carry the same three
fields. Offered rows are emitted even when the status did not change (a
stale `[ ]` resident).

```json
"unblocked": [{
  "note_path": "sase.md", "block_id": "relaunch-failed-agents", "line": 82,
  "text": "Re-launch all failed agents on apollo!",
  "previous_status_symbol": "?", "previous_status_name": "Blocked",
  "status_symbol": "*", "status_name": "Next",
  "inbox": false,
  "trigger": "dependency",
  "hide_removed": false,
  "unblocked_by": [{"note_path": "sase.md", "block_id": "fix-apollo",
                    "text": "Fix apollo machine!"}],
  "link": {"day_file": "2026/20261009.md", "entry_name": "FIX", "entry_line": 37,
           "entry_created": false, "next_up": false, "line": 40,
           "block_link": "[[sase#^relaunch-failed-agents]]",
           "block_id_created": true},
  "offer": {
    "key": "sase.md#^relaunch-failed-agents", "n": 1, "group": "hand_off",
    "destination": {"day_file": "2026/20261009.md", "entry_name": "FIX",
                    "entry_role": "slot", "fallback": false},
    "selected": true, "block_id_needed": false
  }
}],
"still_blocked": [{"note_path": "sase_agents_repo.md", "block_id": "badges", "line": 21,
  "text": "Start adding sase--<name> badges", "status_symbol": "?",
  "reason": "scheduled", "waits_on": 0, "scheduled": "2026-10-13",
  "trigger": "dependency"}],
"unblocked_check": "checked"
```

**`unblocked[]` rows**

- The existing fields keep their meaning; `unblocked` stays on
  `task_complete` and is new on `pomodoro_close`.
- `trigger` is `"dependency"`, `"project_empty"`, `"project_created"`, or
  `"note_pull"`; relation rows use `"relation"`. Every existing dependency
  successor row says
  `"dependency"`; a missing key means an older bob. Project pull-in
  rows say `"project_empty"` (§12.10). Rows for a project note created
  by capture's `@route:id@` say `"project_created"`. Note-pull rows say
  `"note_pull"` and have `unblocked_by: []`. Keep-moving rows
  never appear in `unblocked[]`; they live in `keep_moving[]` with
  `trigger: "last_planned"` (§12.15).
- `hide_removed` is true when this gesture removed a whole-token
  `#hide` from the row's task. Existing successor rows send `false`.
- The row `text` of a project (`^prj`) row is the post-write
  description with `#prj` and `#hide` dropped (display only).
- Human output uses `surfaced` / `would surface` for a pull-in that
  removed `#hide` without linking or changing status (§12.6, §12.10).
- `block_id` holds the minted ID when one was minted, and `""` when D
  has none and none was minted.
- `link` is non-null exactly when this gesture linked D (the offer was
  picked).
  - Line numbers are 1-based in the day text after this item.
  - `day_file` is vault-relative.
  - `entry_name` is `""` when the entry is unnamed.
- `offer` is additive on every offered row:
  - `key`: the offer key (§12.2 KEYS);
  - `n`: 1-based index in the numbered offer list this command reports
    without a selection;
  - `group`: `"hand_off"` | `"relation"` | `"project"` |
    `"project_finished"` | `"keep_moving"` | `"note_pull"`
    (§12.18 / §12.15 / §12.20);
  - `project`: vault-relative path of N, present on the `project` and
    `keep_moving` groups;
  - `after`: event target key for a `relation` group;
  - `destination`: `{day_file, entry_name, entry_role, fallback}` where
    `entry_role` is `"slot"` | `"closing"` | `"implicit"` | `"created"` | `"typed"`
    and `fallback` is true when the implicit destination was used
    because no §12.3 anchor existed;
  - `selected`: true when this offer was picked;
  - `block_id_needed`: true when a pick would mint.
- `not_linked` is one of `already_planned`, `project_task`,
  `project_member`, `hidden`, `disabled`, `not_selected`, or
  `no_destination` (typed placement has no eligible destination).
  Serde omits the key when the row was linked.
  - The cycler-only model adds `failed` and `cancelled`; Rust never
    emits them.
  - `breaker` and `not_planned_today` are never emitted again.
- When `pull_in.close.supported` is true, `offer_closes[]` reports every
  applied card verdict. Each row has the original offer number `n`, stable
  pre-write `key`, `outcome: "done" | "cancelled"`, `note_path`,
  `block_id` (empty when the task has no block ID), and
  `previous_status`; a nonblank Cancel reason is returned as `reason`.
  `recovered[]` uses the existing recovered-task row shape. A dependent
  recovered by a card verdict has `not_linked: "resolved_in_card"`: it is
  written and reported, but is not offered again in this gesture.
- A verdict refusal is a write-free `ok: false` response with a stable
  `code`, Bob-authored error text, and the current offer rows with their
  eligibility descriptors. Existing error exit and JSON conventions apply.

**Requirement rows (`pull_in.reqs`, `kind: "requirements"`)**

Normative contract: §12.25; shared vectors: §12.26. What follows is the
reporting-model view; §12.25 governs on any difference.

Requirement close is additive on the same successor card. A supported
response always includes `pull_in.reqs: {"supported": true, "pending": N}`.
`pending` counts every pre-close Pending requirement on the managed Done
set, including descendants that a later verdict folds. Older bobs omit
the object. `req_outcomes[]` reports applied verdicts and is omitted when
empty.

Normal CLI previews and `--req-choice` clients share one number space
with requirements first, then ordinary offers. `-p all` never selects a
requirement row. Row kind decides the flag:

| Flag | Requirement row | Offer row |
| --- | --- | --- |
| `-k, --carry` | Carry (own task, unlinked) | refused |
| `-p N\|KEY` | CarryPulled (own task, linked, raised Next) | pull in |
| `-X N[=why]` | Drop (`[-]`, optional Cancel Log) | cancel |
| `-x N` | explicit Met (acknowledgement, no req bytes) | complete |
| `-j N\|KEY` | jump pin (navigation only) | jump pin |

Default and explicit Met write no requirement bytes: the owner closes
`[x]` and Pending reqs stay `[ ]`. Carry writes a `[>]` stub and one
real task per disjoint branch. CarryPulled also links that task at the
ordinary successor destination and never stamps `[fresh::]` or
`[unblocked::]`. `-k` plus `-p` on the same requirement is
`offer_verdict_conflict`. A stale keyed replay is `req_close_stale` and
includes a `current` recovery payload.

Handshake: `--require-pull-in-choice` without `--req-choice` is the
legacy client. It keeps offer-only numbering, still advertises
`pull_in.reqs.supported`, omits requirement groups from `pull_in.groups`,
and leaves requirements at Met, so a task-offer number cannot drop a
req. A `--req-choice` client (and the normal CLI, which is req-aware
without either flag) numbers requirements first. With both handshake
flags, Pending reqs alone demand a choice; `-p none` or an explicit
req verdict acknowledges, and a jump pin does not. `offer_count` counts
actionable card rows; `picked_count` counts actual pull-in links.

Human copy prints the requirement group first. The CLI hint is
`-k N own task · -X N[=why] drop · -p N pull in`. Receipts:

- `✓ n requirements met with “S”` (the human line and the receipt are the same line)
- `⊘ Dropped “T”` with optional ` · “why”`
- `→ “T” is its own task now` with optional ` · pulled in`

Dry runs use `would meet` / `would drop` / `would make … its own task`.

Req-only close:

```json
"pull_in": {
  "supported": true, "offer_count": 2, "choice": null, "picked_count": 0,
  "close": {"supported": true, "done_count": 0, "cancelled_count": 0},
  "jump": {"supported": true},
  "reqs": {"supported": true, "pending": 2},
  "groups": [{
    "group": "requirements", "kind": "requirements",
    "owner": {"task_key": "sase.md#^ship", "key": "sase.md#^ship@…",
              "path": "sase.md", "block_id": "ship", "line": 1,
              "text": "Ship parser"},
    "rows": [{
      "offer": {"key": "sase.md#^ship@…/req/1~abcd1234", "n": 1,
                "group": "requirements", "selected": false},
      "req": {"owner": "sase.md#^ship@…", "path": "1", "depth": 1,
              "text": "Handles empty input", "line": 2, "state": "pending",
              "pending_descendants": 0},
      "consequences": {
        "met": "Met when it closes, unless you say otherwise",
        "drop": "⊘ Dropped “Handles empty input”",
        "carry": "→ “Handles empty input” is its own task now",
        "carry_pulled": "→ “Handles empty input” is its own task now · pulled in"
      }
    }]
  }]
},
"req_outcomes": [{
  "n": 1, "key": "sase.md#^ship@…", "verdict": "met",
  "text": "Ship parser", "pulled": false,
  "message": "✓ 2 requirements met with “Ship parser”"
}]
```

Clients treat `owner.key` and `row.offer.key` as opaque. The navigation
picker v6 and the Bob Mac Capture Pull-In card consume these requirement
rows when available; older clients continue without the requirement card.

**Project-created rows (`project_note.successors`)**

A capture item `@route:id@` (Capture's
[Offer a new project's tasks](capture.md#offer-a-new-projects-tasks))
reports its offers on the item's `project_note` object, not under
`task_complete` or `pomodoro_close`, as an additive pair:

- `form`: `"offer"`. Absent for the `^` create form.
- `successors`: rows in the exact `unblocked[]` shape above (the array
  may be empty); absent for the create form. A client that reads every
  offered row must read this array too.

Each row has `trigger: "project_created"`, `inbox: false`,
`hide_removed: false`, `previous_status_*` from the pre-pick render,
final `status_*`, `line`, and `block_id` after any pick, and
`unblocked_by` naming `{note_path: <new note>, block_id: "prj",
text: <^prj text>}`. `offer.group` is `"project"`, `offer.project` is
the new note's basename, and `offer.destination.entry_role` uses the
existing `typed` / `created` / `implicit` vocabulary (`implicit` sets
`fallback: true`); placement is sequential, so a named Pomodoro that
would be created by the first landing is `created` for that row and
`typed` for the next. `offer.key` is `<basename>#^<id>` for a row with a
block ID and `<basename>@<digest>` otherwise, computed with
`note_tasks::stable_task_key` on the render **before** any pick, so it is
the same in preview and submit after IDs are minted or tasks retyped.
Rows are numbered in note order after any other offers in the draft
(order key `(1, (usize::MAX, usize::MAX), basename, line)`: after
recovered-project offers).

A **picked** row has `offer.selected: true`, `status_symbol` `*` (or `?`
under a resolved schedule), a normal `link`, and **also** appears in
`project_note.task_links`, because a pick is an authored-style ` :` link.
Clients must not count it twice. Only open Ready / Next / Pending rows
are offered; the `^prj`, the generated placeholder, blocked, closed, and
unknown-status rows are not. Explicit ` :` children fold under
`already_planned`, `#hide` rows under `hidden`, in the project's
`pull_in.groups` entry (`sub_projects` is `0`). A project blocked by a
future schedule reports `successors: []`, the `project_schedule`
`link_guard`, and nothing links. A later batch item that closes, blocks,
or links a created task drops its offer (SL20 below); a pick survives
only when its final task and link do.

**Keep-moving rows (`keep_moving[]`)**

Every `task_complete` and `pomodoro_close` object carries an additive
`keep_moving` array, always present and possibly empty. Its rows use the
exact `unblocked[]` row shape, with:

- `trigger: "last_planned"`;
- `offer.group: "keep_moving"` and `offer.project: <N path>`;
- `unblocked_by` = PRED(N), the tasks whose close triggered the group;
- `previous_status_*` equal to `status_*` unless picked;
- `link` set only when picked; `not_linked: "not_selected"` when unpicked.

Keep-moving rows **never** appear in `unblocked[]`. Nested
`relation_completes[].task_complete` carries the array automatically.
See §12.15 for the trigger, the offer set, and the copy.

**Relation rows (`relation_successors[]`, `relation_held[]`)** are
additive on `task_complete` and `pomodoro_close`, nested
`relation_completes[].task_complete`, and the capture item for a
toggle. Fields are omitted when no relation event or configured edge
applies. A `relation_successors[]` row uses the `unblocked[]` shape,
with `trigger: "relation"`, `offer.group: "relation"`,
`offer.after: "<note_path>#^<block_id>"`, and `unblocked_by` naming
the event target(s). It adds:

```json
"relation": {
  "label": "starts after", "key": "starts after", "event": "parked",
  "after": [{"note_path": "agents.md", "block_id": "implement",
              "text": "Send implementation prompt"}]
}
```

The `event` is `parked` or `done`. A row in another group carries the
same `relation` object when a relation is a second reason for offering
it. `relation_held[]` carries task identity and display fields, a
reason (`already_planned`, `already_started`, `blocked`, `hidden`,
`has_agent`, or `waits_for`), applicable `waits_on`, `scheduled`,
`project`, and `waits_for` details, plus the relation object. A
`has_agent` row also has `message`, the sentence to show, and
`starts_after` (`{note_path, block_id, text}`) when an
[agent wait label](task-relations.md#24-agent-wait-labels) holds the
agent. `relation_check` is
`checked` or `unavailable` only when the relation lookup gate ran.
Held already-planned rows are JSON-only.

`pull_in.offer_count`, `picked_count`, and the
`pull_in_choice_required` refusal include relation offers. `groups[]`
has one entry for each offered group of every kind, with bob-authored
`copy: {title, why?, tag?, fold?, glyph}`. The `glyph` is one of
`hand_off`, `project`, `project_created`, `project_finished`,
`keep_moving`, `relation`, `note_pull`, or `requirements` (a
requirements group carries the semantic glyph token `"requirement"`,
never a drawn mark). A `note_pull` group also carries
its vault-relative `note` path and the `folded` counts in §12.20. Existing
project and keep-moving groups keep their keys and add `copy`; hand-off and
project-finished groups have no `folded`. Requirement groups carry
`kind: "requirements"`, `owner`, `rows`, and `copy` with
`title`/`scope`/`why`/`history`/`footer`/`hint`; `folded.hidden` counts
explicit historical states when nonzero (§12.25). A relation entry has `group`, an `after` object
(`key`, `note_path`, `block_id`, `text`), `label`, `event`, and `copy`.
Its optional `folded` object counts held rows: `hidden`, `already_planned`,
`blocked`, `already_started`, and `has_agent`; `waits_for` counts their
unreleased targets.
`sub_projects` is always 0 for relations. `folded` is omitted when all
counts are zero; within it, zero `blocked`, `already_started`,
`has_agent`, and `waits_for` counts are omitted. `pull_in.copy` is `{title, capsule, glyph}`.
The strings are specified in §12.18 and are the source for every
client.

**`still_blocked[]` rows**

- `reason` is `waits_on`, `scheduled`, or `project`.
- `waits_on` counts the open prerequisites left.
- `scheduled` is set for `scheduled`, and on a `project` row when the
  project date blocks; otherwise `null`.
- `project` (the reason) is a resident whose project still has an
  open prerequisite or a future `scheduled` date after this gesture
  (§13). The optional `project` field is that note's vault-relative
  path. Muted still-blocked project-offer residents carry `project`
  too. Pull-in still-blocked rows carry `project` (N's path) for every
  reason. `^prj` reports only its own reasons, never a `project_*`
  reason.
- `trigger` is `"dependency"` or `"project_empty"`, same rule as
  `unblocked[]`. Keep-moving candidates fold into the keep-moving
  group's `blocked` / `scheduled` counts instead (§12.15).

**`unblocked_check`**

- `"checked"`: the lookup ran, or the gate proved it unnecessary.
- `"unavailable"`: the dependents snapshot could not be built. The close
  still succeeds with legacy recovery suppressed, but KM31's independently
  safe keep-moving rows still offer (§12.15).
- A missing key means an older `bob`.

**Top-level `pull_in`**

Present on **every** successful capture JSON (dry-run too):

```json
"pull_in": {
  "supported": true,
  "offer_count": 2,
  "choice": null,
  "picked_count": 0,
  "groups": [
    {"group": "project", "project": "sase_foo.md",
     "folded": {"hidden": 0, "already_planned": 0, "sub_projects": 0}}
  ]
}
```

- `supported`: always `true` on a bob that implements this contract.
- `offer_count`: selectable offers in this result (muted/folded rows
  are not offers).
- `choice`: `null` when no `--pull-in` was given; otherwise `"all"`,
  `"none"`, or `"subset"`.
- `picked_count`: how many offers were linked.
- `groups`: one entry per offered group of every kind. Every entry has
  bob-authored `copy: {title, why?, tag?, fold?, glyph}`. Project groups
  carry folded counts (`hidden`, `already_planned`, `sub_projects`);
  keep-moving groups also carry `blocked` and `scheduled` (§12.15);
  relation groups carry the optional held counts described above (§12.18);
  note-pull groups carry `note` and the folded counts from §12.20.
  Requirement groups carry `kind: "requirements"` plus `owner` and `rows`
  with the `copy` and historical `folded` counts from §12.25.
  Hand-off and project-finished groups have no
  `folded` field. The example relation entry is
  `{"group": "relation", "after": {"key": "agents.md#^implement",
  "note_path": "agents.md", "block_id": "implement",
  "text": "Send implementation prompt"},
  "label": "starts after", "event": "parked", "folded": {...},
  "copy": {"title": "Starts after …", "glyph": "relation"}}`.
- `offer_count` and `picked_count` include keep-moving and relation
  offers. The
  `pull_in_choice_required` refusal and its flat `offers` payload include
  them too.

**Elsewhere in the result**

- **`task_complete` top-level `day_file`.** Set to the absolute day file
  path whenever the gesture changed the day file (`ledger` present or a
  successor linked). Previously it was always `null`.
- **`pomodoro_close.next_pomodoro`** names the successor's continuation
  when the successor logic created it.
- **`pomodoro_blocks[].lines[].reason`.** Optional `"unblocked"` on
  added lines that are surviving picked dependency successors,
  `"keep_moving"` on keep-moving picks (§12.15), or `"relation"` on a
  surviving picked relation successor.
- **Net batch reporting (SL20).** After all items are planned, an offer
  whose task is no longer open, or whose later item linked, completed,
  re-blocked, or dropped it, is dropped from its item's `unblocked[]`
  (or `keep_moving[]`) and loses its block-line `reason`. A later item
  that adds open work to N removes N's `project_finished` offer. A later
  item that links any open task of N, or closes R, drops N's whole
  keep-moving group (KM21).
- **`task_blocks`.** Picked dependency successors keep role `unblocked`;
  `TaskBlockRole` gains `KeepMoving` (`"keep_moving"`) for keep-moving
  picks (§12.15) and `RelationSuccessor` (`"relation_successor"`) for
  picked relation successors.

**Shared notice model** (cycler → nav `api.notice.showUnblocked(model)`).
It is the JSON row shape above, kept in snake_case on purpose so one
vocabulary serves Rust, JS, Swift, and the vectors:

```js
{
  version: 1,
  predecessors: [{ note_path, block_id, text }],
  unblocked: [/* rows exactly as JSON, plus not_linked "failed" | "cancelled" */],
  still_blocked: [/* rows exactly as JSON */],
  daily_path: "2026/20261009.md",
  daily_content: "<post-write day text, for the plan chip>" | null,
  failure: null | { count, reason },
}
```

Notice API v3 adds optional `relation_successors[]`, `relation_held[]`,
and `relation_check` with the same snake_case rows described above.
They are absent when the relation gate did not run or no relation row
applies.

### 12.6 Copy

**Copy rules (shared by every surface).**

- One notice per gesture. Completion notices stay silent when nothing was
  unblocked; a note pull with no offers refuses with its folded reason (§12.20).
- A note pull is an explicit request with no predecessor; its copy says
  which note supplied the offers, never that work was unblocked.
- Each completion row reads successor text first, then the destination,
  then the cause. Note-pull rows show their source lane and destination and
  have no predecessor cause.
- Offer lists use group headers: `Hand-offs`, `‹Label› “‹T›”` (§12.18),
  `Project ‹note›`, `Project finished`, and `Keep ‹N› moving` (§12.15). The project group's
  `^prj` is the header, not a choice, when N still has open work. Note-pull
  groups use `Pull from ‹N›` (§12.20).
- Keep-moving surfaces always lead with **why** and always say **not
  dependents**; they never use 🔓 or the word "unblocked". Their glyph
  is ⏭. See the §12.15 copy table and mocks.
- Relation rows use the 🪢 glyph (Obsidian `link-2`, Mac `link`), a
  neutral accent, and the configured relation label. They never use
  🔓 or the word "unblocked". Relation groups say which relation fired,
  what happened to its target, and that these are the user's links
  rather than dependents. Use the exact §12.18 copy.
- Note-pull rows use the 📥 glyph (Mac `tray.and.arrow.down.fill`) and the
  existing Next status colour token because a picked Ready task becomes
  Next. Their tag is `ready in ‹N›`; use the exact §12.20 copy table.
- Use only existing glyphs: 🔓 unblocked (Mac `lock.open.fill`), 🔒
  still blocked (Mac `lock.fill`), ✓ done.
- Use only existing `--task-status-*` colour tokens, with no new hex
  values.
- Show at most 3 rows (linked, then not linked, then still blocked),
  then `+N more`. This is a display limit, not an insertion limit. The
  picker itself has no row cap: grouping and a filter handle large
  lists.
- Never lead with a block ID.
- Truncate task text to 48 characters with `…`.
- Drop breaker copy from new output. Older payloads may still render
  `not linked · more than 5`.

**Notice text** (`successorNoticeText(model)` in the cycler, and the Mac
notification line). This is the plain fallback and walk-toast form:

| Situation | Text |
| --- | --- |
| One linked | `🔓 Next in FIX: Re-launch all failed agents on apollo!` |
| Several linked, one entry | `🔓 3 linked → SASE: Review memory beads, Ship AGENTS.md…, +1` |
| Several entries | `🔓 3 linked · FIX, SASE` |
| Created continuation | `🔓 Next in new BOB session (next up): Re-launch…` |
| Not pulled in | `🔓 7 unblocked · not pulled in` |
| No destination | `🔓 Unblocked: Book flights (Ready) · no open Pomodoro` |
| Recovered only | `🔓 Unblocked: Book flights (Ready)` |
| Project member | `🔓 Unblocked: Draft the pitch (Ready) · project member` |
| One linked pull-in | `🔓 Next in FIX: Ship the outcome! · project has no open tasks` |
| Surfaced only | `🔓 Surfaced: Ship the outcome! (Ready) · project has no open tasks` |
| Pulled-in summary | `🔓 Pulled in 2 of 7` |
| Partial failure (Obsidian) | `⚠ Closed Fix apollo machine! — couldn't link 1 successor (daily note changed)` |
| No nav picker | offers listed as `not pulled in` |

**Obsidian: the `Unblocked` card** (nav's notice family,
`bob-nh-notice is-unblock`).

```text
┌──────────────────────────────────────────────────────────────────┐
│ 🔓  Unblocked   1 → FIX                     ✓ Fix apollo machine! │
│  ＋ Re-launch all failed agents on apollo!               [ Next ] │
│  🔒 Start adding sase--<name> badges · waits until Oct 13         │
│ ──────────────────────────────────────────────────────────────── │
│  (plan 10/10)  (added ^relaunch-failed-agents)  (Alt+N releases) │
└──────────────────────────────────────────────────────────────────┘
```

- **Header.**
  - 🔓 sits in the existing glyph slot.
  - The title is `Project empty` when every row is a project pull-in
    row (`trigger: "project_empty"`), otherwise `Unblocked`.
  - The count chip reads `n → NAME` / `n → new NAME session` /
    `n linked` / `n not pulled in`, plus `· next up` when it applies.
  - The right-aligned muted receipt reads `✓ <predecessor>`, or
    `✓ N tasks`.
- **Rows.**
  - **Linked rows** show `＋ text`, a lane pill (`Next`), `↗ <note>`
    when D lives in a different note than its first predecessor, and
    `inbox` when D lives in an inbox file. Project pull-in rows add a
    muted `no open tasks` chip after the lane pill.
  - **Not-linked rows** show the text, a lane pill (`Ready`/`Next`), and
    a muted reason: `already planned`, `not pulled in`,
    `no open Pomodoro`, `project task`, `project member`, `hidden`,
    `linking off`, `couldn't link`, or `cancelled`. Project pull-in
    rows add the same `no open tasks` chip.
  - **Still-blocked rows** are muted: `🔒 text · waits on N more` or
    `· waits until Oct 13`. A `reason: "project"` row reads
    `· blocked by project` (`· project until <date>` when `scheduled`
    is set). Nav renders the legacy `project_dependency` /
    `project_schedule` reasons from older cycler bundles the same way.
    Still-blocked pull-in rows add `· no open tasks`.
  - Clicking a row opens that task (`app.workspace.openLinkText`).
- **Footer chips.**
  - The plan meter on the post-write daily content, which turns warn/🔴
    when over.
  - `added ^id`, or `added N block IDs`.
  - `Alt+N releases` (muted), shown when anything was linked.
- **Duration.** 6 s plus 1 s per extra visible row, capped at 10 s.
- **No nav.** Without nav (or with `api.notice` missing, or
  `api.successors?.version < 1`), show a plain
  `new Notice(successorNoticeText(model))` listing offers as
  `not pulled in`. No links.
- **Walk landings.** The gesture keeps its **single** walk toast. The
  successor picker holds the review-walk gesture lock while it is
  open; after it settles (including Esc) the walk advances exactly
  once and the pull-in result composes into `outcome.notice` as the
  line after `✓ Done · <task>`. No card is shown. Inserted rows never
  steal focus or cause a second advance. Ctrl+Enter never steps from a
  lane row onto a checklist row. A double-press guard ignores Enter carrying
  modifiers, key repeats, and presses within ~350 ms of opening.

**Bob Mac Capture: preview first, choice step, notification second.**
Preview is the primary surface because it explains before anything is
written. The app stays a thin client: bob computes offers and does the
write; the app adds an in-panel multi-select choice step on Return
when the latest preview has offers, then passes `--pull-in` on the one
atomic `bob capture`. Numbered offer rows appear on the `!` and close
cards under group headers, with the hint `↩ choose what to pull in`.

- **`!` card unblocked rows.**
  - **Offered.** Numbered `offer N` rows with group headers. Destination
    capsule (`→ FIX` / `→ new BOB · next up` / `→ implicit`).
  - **Linked (after a pick).** `lock.open.fill` in the Next tint,
    monospaced `[?] → [*]  Re-launch…`, and a trailing destination
    capsule. A caption reads `added ^id` when an ID was minted. An
    `inbox` capsule appears when it applies.
  - **Not linked.** `lock.open.fill` in secondary colour,
    `[?] → [ ]  text`, and a caption with the reason
    (`Ready · not pulled in` / `Ready · no open Pomodoro` /
    `Ready · project member`).
  - **Still blocked.** `lock.fill` in tertiary colour, `text`, and a
    caption reading `stays Blocked · waits on 1 more` /
    `· until Oct 13`.
- **`x` close card.** Gains an **Unblocked** section under its task
  rows, with the same row views.
- **Block diff.** An added line with `reason == "unblocked"` gets a small
  trailing `lock.open.fill` badge with `.help("Unblocked successor")`,
  so the successor visibly sits under its struck predecessor.
- **Notification.** One extra body line, taken from the notice-text table
  above, reporting what was pulled in. There is never a second
  notification. With only recovered rows, keep today's
  `· unblocked A, B`.
- **Open Note(s)** includes the daily note whenever anything was linked.
- **Esc** on the Mac choice step returns to the draft with nothing
  written (the close has not happened yet). ⇧↩ submits with none.

**Human output** follows the existing word-led rows (`dry run`:
`would link`). Numbered `offer N` rows print under group headers after
the `ledger` line for `!`, and after the task rows and before `next:`
for closes. A dry-run hint shows `-p 1,2 · -p all`, followed by
`· -x N done · -X N[=why] cancel` when an unresolved offer supports a
verdict. A real run without a pick says the offers were not pulled in and
names Obsidian / Bob Mac Capture / Ctrl+Shift+Enter as the way to link later:

```text
✓ completed [*] → [x] Fix apollo machine!  sase.md ^fix-apollo
  ledger  Task Link struck in FIX · 2026/20261009.md
  Hand-offs
  offer 1  [?] Re-launch all failed agents on apollo!  sase.md ^relaunch-failed-agents → FIX
  offer 2  [?] Book flights  travel.md ^book-flights → FIX
  linked [?] → [*] Re-launch all failed agents on apollo!  sase.md ^relaunch-failed-agents → FIX · added ^relaunch-failed-agents
  unblocked [?] → [ ] Book flights  travel.md ^book-flights · not pulled in
  linked [ ] → [*] Ship the outcome!  proj.md ^prj → FIX · project has no open tasks
  surfaced Ship the outcome!  proj.md ^prj · project has no open tasks
  still blocked  Start adding sase--<name> badges  sase_agents_repo.md ^badges · until 2026-10-13
  still blocked  Ship the outcome!  proj.md ^prj · project has no open tasks · waits on 1 more
plan 10/10 links
```

- **Destinations:**
  - `→ FIX`
  - `→ FIX (next up)`
  - `→ new BOB session (next up)`
  - `→ new session` for an unnamed created entry
  - `→ line 37` for an unnamed existing entry
- **Reason suffixes:**
  - `· already planned`
  - `· not pulled in`
  - `· no open Pomodoro`
  - `· project task`
  - `· project member`
  - `· hidden`
  - `· linking off`
- **Project pull-in.** A pull-in that linked R uses `linked` / `would
  link`. A pull-in with no link and no status change uses `surfaced` /
  `would surface`. Every project row puts `· project has no open tasks`
  before any reason suffix.
- **Still-blocked suffixes (Rust human):** `· waits on N more`,
  `· until YYYY-MM-DD`, `· project <path>`. The nav card keeps
  `· blocked by project` and `· project until <Mon D>`.
- A row with no block ID omits ` ^`, as today.

### 12.7 Performance

| Layer | What | Effect |
| --- | --- | --- |
| 0. `[id::]` gate | Before any lookup, check the **staged** post-close lines of C for an `[id::]` field. | Zero extra I/O for about 96% of closes, in Rust and JS. It also speeds up today's Ctrl+Enter recovery. |
| 1. Lazy context | `DependencyContext` builds `discover` only for items that need the dependency pool. `!` resolves notes from a walk-only index. | `hello` / `x` previews go from about 270 ms to about 40 ms on apollo. |
| 2. Prefiltered parallel snapshot | One batch-scoped dependents snapshot. Byte reads run in parallel, and a prefilter keeps only notes containing `dependsOn` or `id::`. Staged files always overlay disk. Shared by every `!` and close item in the batch, never cloned per item. | About 30 ms per batch, paid only when the gate passes. |
| 3. Obsidian Tasks cache | When Tasks reports Warm, build a reverse index `id → dependents` from `getTasks()`. Open editor buffers override the cache. Read only the candidate notes and today's daily note. A cold cache falls back to the full scan. Tasks under dot-directories and the always-excluded names (`_conflicts`, `_generated`, `_templates`, …) are dropped, matching `vault_note_paths`; the cold scan applies the same filter. | The notice lands about 50 ms after the keypress. |
| 4. Project offers | Enumerate residents from N's already-staged text plus the dependents snapshot the gate already allows. No extra vault walk for descendant notes. | The `^bar` → `sase_foo` case costs one staged-note read. |
| 5. Relation sources | Only when successor labels, `plan.link_unblocked`, an event, and a target block ID pass their gates, scan the shared batch path set once, prefilter LINKS and target block links, and overlay staged files. | One source snapshot shared with the dependents byte pass when both run; no LINKED FROM or persistent cache. |
| No daemon, no persistent cache | A validated cache needs a stat walk (32–55 ms) that costs as much as layer 2. | Respects the thin-client rule: no Swift-side dependency or placement logic. |

**Targets.** Measured on apollo with a release build, against a temporary
**copy** of `~/bob` (never the live vault):

- `hello` and `x` dry runs take ≤ 40 ms;
- a `!` or `x!` that closes a real prerequisite takes ≤ 70 ms;
- an enabled `x*` that parks a live-linked task takes ≤ 70 ms;
- adding the dependents pass on top of a relation `!` adds ≤ 5 ms;
- `capture-parse` does no new work;
- a note-pull dry run on a release build against a temporary vault copy
  stays within 70 ms; non-pull drafts do no note-pull work;
- no extra spawn is needed to report results.

**Measured 2026-11-02 (bob-cli-fs.4.1.6).** Isolated Apollo scratch copy
of `~/bob`, never the live vault. Feature-gated comparison: pre-relation
baseline `8c7e710306d0e49b52376e5d6d85f52dfd73f722` (parent of
`30ae6ac9`) versus candidate `d53756fdd5b33121191130c07a1715f9d7d481e4`
plus the capture previous-daily relative-path fix and SA coverage in
this change.

- Host: apollo, Intel Xeon Platinum 8168 @ 2.70 GHz, x86_64.
- Toolchain: rustc 1.95.0 (59807616e 2026-04-14), cargo 1.95.0
  (f2d3ce0bd 2026-03-21), same on the build host.
- Scratch: 4.0G, 6848 Markdown files (6847 from the copy plus the
  synthetic `capture-measure.md` fixture). Private task text was not
  copied into this page; the timed gestures used only that fixture.
- Sample: five discarded warmups per binary and case, then 25
  interleaved dry-runs (`capture --dry-run --no-clip --no-ref -f json`)
  with baseline/candidate order swapped each round. p95 is nearest rank
  (`ceil(0.95 × n) − 1`).
- Binaries: baseline sha256
  `205d050023e867f1aca3348f780648cc6485b6d5ebbd8954f2ae55b694ed2ef7`,
  candidate sha256
  `04761beb5c50af85614eceb2f8ea9e21342940e138a09e9f7be8fdc31bbca949`,
  distinct inodes. Workspace `CARGO_TARGET_DIR` /
  `CARGO_BUILD_BUILD_DIR` must be unset or overridden per tree;
  otherwise Cargo 1.95 hardlinks both `--target-dir` outputs onto one
  inode.

```bash
git worktree add --detach .build/relation-baseline \
  8c7e710306d0e49b52376e5d6d85f52dfd73f722
env -u CARGO_BUILD_BUILD_DIR -u RUSTC_WRAPPER \
  CARGO_TARGET_DIR="$PWD/.build/release-baseline" CARGO_INCREMENTAL=0 \
  bash -lc 'cd .build/relation-baseline &&
    cargo build --locked --release --bin bob'
env -u CARGO_BUILD_BUILD_DIR -u RUSTC_WRAPPER \
  CARGO_TARGET_DIR="$PWD/.build/release-candidate" CARGO_INCREMENTAL=0 \
  cargo build --locked --release --bin bob
install -T .build/release-baseline/release/bob .build/bins/bob-baseline
install -T .build/release-candidate/release/bob .build/bins/bob-candidate
SCRATCH=$(ssh apollo 'mktemp -d /tmp/bob-cli-relations.XXXXXX')
ssh apollo "cp -a ~/bob '$SCRATCH/vault'"
scp .build/bins/bob-baseline .build/bins/bob-candidate apollo:"$SCRATCH/"
# Each sample writes a synthetic capture-measure.md / 20261102.md fixture
# into the scratch copy (never ~/bob), sets BOB_DIR, BOB_DAY_FILE,
# BOB_CONFIG_FILE, BOB_NOW=2026-11-02 09:30:00, and isolated XDG_*, then
# times: hello, x, x*, !capture-measure:implement, and the same ! with
# [dependsOn:: implement] on the source.
```

| Case | Baseline median / p95 | Candidate median / p95 | Δ median |
| --- | --- | --- | --- |
| `hello` | 32.23 / 64.15 ms | 29.59 / 51.47 ms | −2.64 ms |
| `x` | 31.42 / 108.14 ms | 31.11 / 58.72 ms | −0.31 ms |
| `x*` park | 170.79 / 223.35 ms | 360.72 / 456.16 ms | +189.93 ms |
| `!` Done | 219.87 / 271.89 ms | 356.28 / 517.04 ms | +136.41 ms |
| `!` with dependents | 234.98 / 281.46 ms | 369.04 / 462.79 ms | +134.06 ms |

Candidate dependents-pass delta (`!` with `[dependsOn::]` minus
relation-only `!`): **+12.76 ms**.

Budget notes:

- `hello` / `x` **medians** meet ≤ 40 ms. The candidate is slightly
  faster than the pre-feature baseline, so the relation gate adds no
  ordinary-capture work. p95 exceeds 40 ms on both binaries (`x`
  baseline p95 108.14 ms); treat that as apollo load, as with other
  interleaved host measurements.
- The ≤ 70 ms `!` / `x!` target is already missed on the pre-feature
  baseline at this vault size (219.87 ms median). Enabled `x*` parking
  a live-linked task is 360.72 ms median with the feature on (170.79 ms
  without).
- The shared byte pass keeps relation-plus-dependents close to
  relation-only. The ≤ 5 ms dependents-pass add is missed (+12.76 ms);
  the same add on the pre-feature baseline is +15.11 ms.

SA1 `x*` and SA4 `!` human and JSON smokes passed on a tiny local vault
and on this scratch copy.

**Re-measured 2026-11-02 after relation-overhead fixes.** Same §12.7
method on apollo: release baseline
`8c7e710306d0e49b52376e5d6d85f52dfd73f722` against candidate
`b4a17e86622bc3cf6145f7fb105b1f985f6ce621` plus the uncommitted
perf working tree (8 files, working-tree diff sha256
`02bca984d5532aeed0bcc53f6e6a2a59e27244c1ab8f47b74abdda953277c830`).
Isolated scratch copy of `~/bob`, never the live vault.

- Host: apollo, Intel Xeon Platinum 8168 @ 2.70 GHz, x86_64.
- Toolchain: apollo rustc 1.95.0 (59807616e 2026-04-14), cargo 1.95.0
  (f2d3ce0bd 2026-03-21); local build host rustc 1.95.0
  (59807616e 2026-04-14).
- Scratch: 4.1G, 6847 Markdown files in the copy (the timed gestures
  use only the synthetic `capture-measure.md` fixture). Private task
  text was not copied into this page.
- Sample: five discarded warmups per binary and case, then 25
  interleaved dry-runs (`capture --dry-run --no-clip --no-ref -f json`)
  with baseline/candidate order swapped each round. p95 is nearest rank
  (`ceil(0.95 × n) − 1`). Fixed `BOB_NOW=2026-11-02 09:30:00` with
  isolated `BOB_CONFIG_FILE` and `XDG_*`.
- Binaries: baseline sha256
  `205d050023e867f1aca3348f780648cc6485b6d5ebbd8954f2ae55b694ed2ef7`,
  candidate sha256
  `62a4d8c2db23484534e55fc93b82a46021677f7749b17bfb8c884f8858d7c2de`,
  distinct inodes.

| Case | Baseline median / p95 | Candidate median / p95 | Δ median |
| --- | --- | --- | --- |
| `hello` | 27.51 / 45.97 ms | 27.60 / 36.50 ms | +0.10 ms |
| `x` (plain) | 27.71 / 99.35 ms | 26.88 / 44.99 ms | −0.83 ms |
| `x*` park | 152.10 / 219.18 ms | 235.93 / 321.82 ms | +83.83 ms |
| `!` Done | 183.62 / 232.28 ms | 250.94 / 344.18 ms | +67.32 ms |
| `!` with dependents | 198.89 / 225.22 ms | 242.57 / 419.52 ms | +43.69 ms |

Candidate dependents-pass delta (`!` with `[dependsOn::]` minus
relation-only `!`): **−8.37 ms**.

Budget notes (re-measured):

- `hello` meets ≤ 40 ms on median and p95. Plain `x` meets on median
  (26.88 ms) and misses p95 by about 5 ms (44.99 ms); the baseline `x`
  p95 (99.35 ms) shows the same apollo-load variance as the earlier run.
- The ≤ 70 ms `!` / `x*` target is still missed on both binaries at this
  vault size: baseline `!` 183.62 ms and `x*` 152.10 ms medians already
  miss, and the relation-enabled candidate is `!` 250.94 ms and `x*`
  235.93 ms. The overhead fell by roughly half since the 2026-11-02
  bob-cli-fs.4.1.6 measurement (`x*` Δ +189.93 ms → +83.83 ms, `!` Δ
  +136.41 ms → +67.32 ms), but `!` with relations enabled is not within
  a few ms of relations disabled, and `x*` still adds well beyond the
  shared byte pass. The remaining `!` gap predates this epic and stays
  filed as **bob-cli-gc**; no `!` budget is declared met here.
- The ≤ 5 ms dependents-pass add is met on medians (−8.37 ms), against
  +12.76 ms in the earlier run. Candidate `!` with dependents p95
  (419.52 ms) stays noisy under apollo load, above the relation-only
  `!` p95 (344.18 ms).
- SA1 `x*` and SA4 `!` human and JSON smokes passed on this scratch copy
  (park human 376.15 ms / json 266.97 ms, bang human 398.37 ms /
  json 285.99 ms) and on a tiny local vault during the same run.

**Re-measured 2026-11-03 after capture relation-source narrowing.** Athena
same-binary on/off, then apollo master-vs-candidate using the §12.7
scratch method. Never the live vault.

- Host (athena): AMD Ryzen Threadripper 3970X, 64 CPUs, x86_64.
- Host (apollo): Intel Xeon Platinum 8168 @ 2.70 GHz, x86_64.
- Toolchain: rustc 1.95.0 (59807616e 2026-04-14), cargo 1.95.0
  (f2d3ce0bd 2026-03-21) on both hosts.
- Commit: master `a414c171` plus the uncommitted perf working tree (9
  files, working-tree diff sha256
  `e0baf0b5571e568f95c12f847874023bb239a12d5b19721623c7365b14b6a43a`).
- Binaries: master sha256
  `e324dd2fcdc359e1b7f379c39b315a94f03c2201c711517c00602309590e5c09`,
  candidate sha256
  `ab7eccb1a9ee25de1d58f884207af980d5fbbad8d5eb40803a0b19e95fe4e6bc`.
- Athena scratch: Markdown-only rsync of `~/bob` (6847 notes) plus
  synthetic `capture-measure.md` / `2026/20261102.md`. Isolated
  `BOB_DIR`, `BOB_DAY_FILE`, `BOB_CONFIG_FILE`, `BOB_NOW=2026-11-02
  09:30:00`, and `XDG_*`. `off.yml` empty; `on.yml` is
  `relations.successor_labels: [starts after]`.
- Athena sample: `hyperfine -N -w 5 -r 30 --export-json`, same candidate
  binary, configs toggled. Medians from
  `results[].summary.time_wall_clock.median` (hyperfine 2 has no
  top-level median).
- Apollo sample: `ssh apollo`, `cp -a ~/bob` into `mktemp -d`, five
  discarded warmups then 25 interleaved dry-runs of master vs candidate
  with order swapped each round, isolated `on.yml` and `XDG_*`, p95
  nearest rank (`ceil(0.95 × n) − 1`). Cases are `hello`, `x`, `x*`,
  `!capture-measure:chore` (`!noid`), `!capture-measure:implement`, and
  the same `!` after adding a `[dependsOn:: implement]` follower.

Athena same-binary on − off wall ms (CPU off → on):

| Case | Before off / on / Δ | After off / on / Δ | CPU after |
| --- | --- | --- | --- |
| `hello` | 13.70 / 14.00 / +0.30 | 14.38 / 14.20 / −0.18 | 14.22 → 14.05 |
| `x` | 55.82 / 56.88 / +1.06 | 57.58 / 57.73 / +0.15 | 57.35 → 57.51 |
| `x*` park | 56.63 / 97.94 / +41.31 | 55.78 / 77.83 / +22.05 | 55.59 → 396.94 |
| `!noid` | 58.35 / 86.01 / +27.66 | 58.06 / 72.05 / +13.99 | 57.87 → 379.93 |
| `!implement` | 76.12 / 98.11 / +21.99 | 74.64 / 80.74 / +6.10 | 386.79 → 398.81 |

D after = `!implement` off − `!noid` off = **16.58 ms**.

Apollo master vs candidate (relations enabled), median / p95:

| Case | Master median / p95 | Candidate median / p95 | Δ median |
| --- | --- | --- | --- |
| `hello` | 26.76 / 58.37 ms | 27.22 / 41.04 ms | +0.46 ms |
| `x` | 153.21 / 210.30 ms | 153.07 / 220.62 ms | −0.14 ms |
| `x*` park | 237.55 / 345.74 ms | 196.60 / 226.10 ms | −40.95 ms |
| `!noid` | 210.85 / 241.72 ms | 179.02 / 251.19 ms | −31.83 ms |
| `!implement` | 229.22 / 329.51 ms | 199.96 / 268.97 ms | −29.26 ms |
| `!` with dependents | 267.65 / 363.13 ms | 210.06 / 305.75 ms | −57.59 ms |

Budget notes (re-measured):

- **A** (`!implement` shared pass, athena on − off) is **+6.10 ms**
  against ≤ +5 ms. Serial snapshot clones and the vault-wide
  `NoteIndex` rebuild are gone (classify 0.06 ms, integrate 0.17 ms).
  The leftover is `SuccessorTypeRouting::load` for the relation offer
  that the relations-off close does not build, plus ~1 ms of source
  overlay. Temporary stderr stage timers recorded that split and were
  removed before commit.
- **B** (`!noid`) is **+13.99 ms** against D+5 = 21.58 ms, **met**. The
  residual is the design-accepted relation-only byte pass (catalog walk
  plus parallel read/classify).
- **C** (`x*`) is **+22.05 ms** against D+5 = 21.58 ms, **0.47 ms
  over**. The byte pass is ~13 ms of that; offer routing is ~2 ms.
  Stretch `x*` with relations on is 77.83 ms against ≤ 70 ms; relations
  off already meets that stretch (55.78 ms).
- `hello` and plain `x` stay flat within noise. Existing zero-read tests
  still pass.
- Apollo `x*` / `!` medians fall 29–58 ms versus unfixed master, and
  still miss ≤ 70 ms because the pre-feature `!` path is already over
  that budget. That baseline stays **bob-cli-gc**. Apollo `x` ~153 ms
  (versus earlier ~27 ms) is host-load variance; both binaries match.
- SA1 `x*` and SA4 `!` JSON smokes passed on the athena scratch copy:
  relations on yield `event: parked` / `event: done` with a Starts
  after group; relations off yield no group.

### 12.8 Kill switch

`plan.link_unblocked: true` and `plan.keep_moving: true` live in
`~/.config/bob/config.yml` and are read by Rust and the cycler. The
config keeps its boolean spelling; `true`, the default, now means
**offer**. Setting `link_unblocked` to `false` turns off **offering,
linking, and minting**:

- close-time recovery still runs and still uses the derived rank;
- each unblocked row reports `not_linked: "disabled"`;
- no picker, no `--pull-in` effect, no offers in JSON;
- project pull-ins obey the same kill switch: no offer, no link, status
  unchanged, `not_linked: "disabled"`; un-hiding still happens
  (§12.10).
- `plan.keep_moving: false` disables only the keep-moving trigger
  (§12.15): no `keep_moving` group, no array, no picker section. Other
  groups follow their own switch.
- An empty `relations.successor_labels` list also disables relation
  offers. With either relation gate off, no relation-source scan runs
  and relation fields are omitted; other offer groups follow their
  own switches.

Recovery is the honest half of the feature and costs nothing extra once
the dependents are found. An invalid value falls back to `true` and
surfaces through the existing invalid-plan-config warning paths
(`docs/plan.md` "Invalid values"). An invalid `keep_moving` falls back
to `true` through the same warning paths.

### 12.9 Undo

- **One pick.** Alt+N on its link releases it, as the inverse of what
  was written. The card's chip teaches this.
- **The whole gesture, in Obsidian.** Reopening the predecessor the same
  day takes back its picked successor links if they are untouched, and
  restores the pre-pass lines it owns, including picked rows' freshness
  fields (`[fresh::]`, `[unblocked::]`, `[keeps::]`). This uses an
  in-memory receipt; nothing is stored in Markdown. For a project
  pull-in, the receipt also stores R's full pre-edit line and restores
  that line byte-for-byte (status, `#hide`, and freshness) when R's
  current line is still the line the pass wrote (§12.10).
- **Rust.** No reopen take-back, as today.
- **Not undo.** Deleting the bullet or pressing `u` in the editor leaves
  the sticky Next. That is the general sticky-lane cost.

### 12.10 Project pull-in

When a close gesture empties a project, do immediately and visibly what
`bob projects sync` would do within 15 minutes: remove `#hide` from
`^prj`. The link step becomes a `project_finished` offer. "Empties"
uses sync's own predicate, so sync never re-hides a pulled-in `^prj`.
Implementations copy the PP table (§12.11) into their tests, citing the
vector id in a comment. If an implementation disagrees with a vector,
fix this section first in the same change.

A pulled-in `^prj` is never Blocked when linked (Rule steps 1–3), so
§13.5 consumption and "never link a Blocked task" hold. Dependency
promotion never raises a `^prj` target; a picked Task Link raises `^prj`
to Next like any other task, including this close-gesture pull-in.

**Terms**

```text
C           = tasks this gesture moved open → Done (§12.2)
N           = a project note: outside done/, not a canonical daily note,
              frontmatter type project, non-terminal status, exactly one
              open ^prj task R (bob projects sync's recognition), AND
              sync can plan N: its scan reports no issue for the file
              (e.g. exactly one ^prj-anchored line, at most one valid
              inline [scheduled::] on ^prj). The effective status is
              non-terminal as sync computes it.
REMAINING(N)= sync's effective-unhidden count on the staged text: open
              #task lines other than R, outside fenced code, whose mark
              is not x / X / -, carrying no whole-token #hide
              (= sync's open_unhidden_count: [?], custom marks, nested,
              #ref and blockquoted lines count) …
              … except when a project schedule applies (see SCHED). Then
              a hidden ordinary open task with fewer than two scheduled
              fields also counts, because sync strips its #hide.
              N's idea note counts too. Its tasks carrying #hide never
              count, because sync does not edit them.
SCHED(N)    = sync's project schedule: a leftover frontmatter
              `scheduled` on an open ^prj, else R's inline
              [scheduled::]. Rule step 2 compares SCHED(N), not only
              R's inline field, with today.
SUBOPEN(N)  = if N has a real `[!projects]` catalog, it counts catalog
              rows whose leading glyph is not ✅ (Done) or ❌ (Canceled);
              otherwise it reads R's legacy "🧩 **Sub-projects:**" marker,
              where anything but ~~[[child]]~~ ✅ or ~~[[child]]~~ ❌ is
              open. A struck legacy link without ✅/❌ is still open.
EMPTY(N)    = REMAINING(N) = ∅ and not SUBOPEN(N), on the staged
              post-gesture text
```

SUBOPEN reads the catalog when present and ignores the legacy marker in
that case. Catalog rows are open unless their leading glyph is ✅ or ❌,
including ⚠️ rows; multiple catalogs contribute their rows, and a matching
`closed_child` stem is ignored in either format. With no catalog, the
sync-maintained marker remains the fallback, so older notes continue to
work. A malformed `[!projects` opener makes R unplannable instead of
falling back to a possibly stale marker. Rust and JavaScript readers share
the vectors in `tests/fixtures/project_catalog/vectors.json`.

The reader uses these local lines instead of child notes' `parent:`
frontmatter, which would need a vault-wide walk. Sync maintains the
catalog and legacy marker, so either may lag until its next run. A missed
pull-in means sync surfaces R on its next run; an extra pull-in means sync
re-hides R, and R stays Next until Alt+N or a close.

**Trigger**

A pull-in candidate is the open `^prj` R of a project N such that
EMPTY(N), R ∉ C, and one of:

- (a) C contains a task in N or its [idea note](idea-notes.md) other than
  R: the gesture closed N's last task.
- (b) R is a dependent candidate of C (its `[dependsOn::]` names a task
  in C). This gesture removed R's last blocker.

- (c) C contains the `^prj` of a project K with `parent(K)` = N,
  R ∉ C, and EMPTY(N) holds with N's marker entry for K read as
  closed. `preds(R)` = {K's `^prj`}, anchored by its slot, the
  closing entry, or inherit (§12.3). Reuses `trigger:
  "project_empty"`, its copy, and its rows; `unblocked_by` names K's
  `^prj`. Cost: one parent resolution plus one read of N, and only
  when C contains a closed `^prj` whose note has `parent:`. Every
  other close is unchanged.

`preds(R)` is the set of tasks in C that triggered R: N's closed tasks,
R's closed prerequisites, or — under trigger (c) — K's `^prj`.

**Rule** (both engines)

```text
FOR EACH candidate R (one row per R; a pull-in replaces R's SL11
project_task row):
  1. R has open prerequisites after the gesture
                                  → still_blocked{reason: waits_on}
  2. SCHED(N) > today             → still_blocked{reason: scheduled}
  3. R carries `#prj_is_blocked`
                                  → still_blocked{reason: project,
                                     project: parent(N)}
     (the tag means N inherits a reason from an ancestor, so a
     pull-in still never links a Blocked ^prj. this applies to
     every trigger. steps 1–3 leave R's line byte-identical,
     #hide included)
  4. From here on, remove every whole-token #hide from R
     (unconditional; picked or not).
  5. R had a live link before the gesture
                                  → not_linked: already_planned;
                                    ' ' / '?' → '*'
  6. no task in preds(R) has an anchor
                                  → OFFER at IMPLICIT DESTINATION, group
                                    project_finished; if implicit
                                    resolution fails → not_linked:
                                    no_destination; recover rank
  7. cancelled close (cycler only)
                                  → not_linked: cancelled; recover rank
                                    (never offer)
  8. plan.link_unblocked is false → not_linked: disabled; recover rank
                                    (no offer)
  9. otherwise                    → project_finished OFFER at the
                                    earliest anchor among preds(R)
                                    (§12.3 slot / closing / inherit);
                                    linked when picked; unpicked
                                    recovers with not_linked:
                                    not_selected
recover rank : '?' → '*' if R has a live link in the post-gesture day
               text, else ' '; other statuses unchanged. A Ready
               landing (`' '`) writes `[unblocked::]` when
               freshness.md §5's WRITE rule applies; a Next landing
               (a pick) stamps [fresh:: today] instead and skips
               `[unblocked::]` (UB4). The WRITE rule is evaluated on
               R's line AFTER step 4 removed #hide, so the hidden skip
               never applies to a pulled-in R. When R was `[?]` and
               leaves Blocked through steps 5–9, §12.2 PROJECT OFFERS
               run for N exactly as for a `project_task` recover
               (PDC2/PDC3).
BREAKER      : deleted. Pull-ins are ordinary offers.
ORDER        : pull-ins sort with offers (§12.2 ORDER: group, anchor,
               note path, line)
ROWS         : unblocked[] gets a row when the gesture changed R's
               status, removed #hide, offered R, or linked R.
               still_blocked[] always gets a row for steps 1–3. An
               already-Next, already-linked, visible R produces
               nothing.
               A surfaced row removed #hide without linking or changing
               status: `previous_status_symbol` == `status_symbol`,
               `hide_removed: true`, `link: null`, and its `not_linked`
               reason (`not_selected` when offered and unpicked).
```

Status follows the pick rule: ` ` and `?` become `*` when picked; `*`
and `/` are unchanged. A Pending `^prj` is never demoted
(`decisions:task-lanes-are-sticky`). An unpicked `^prj` stays at its
recovered rank.

**Gate.** The `[id::]` gate still guards the dependents lookup only.

- Detecting (a) reads only the staged post-gesture text of C's own
  notes. Both engines already hold that text.
- The vault-wide dependents snapshot is built only when needed:
  - some task in C carries `[id::]` (as today); or
  - a candidate R carries `[dependsOn::]`. Steps 1 and 3 need
    vault-wide openness in that case; or
  - a candidate R has status `?` and some open resident of N carries a
    non-empty `[dependsOn::]`. The §12.2 PROJECT OFFERS cascade checks
    residents' own prerequisites vault-wide in that case.
- If the snapshot is unavailable, set `unblocked_check: "unavailable"`
  and write no pull-in or project offer.
- Closes outside project notes cost nothing extra. The cycler's
  zero-read wiring test must keep passing.

**Writes**

- **R's line.**
  - The status changes per the Rule.
  - Every whole-token `#hide` is removed. `#hidden` and `#hideaway`
    stay.
  - Whitespace is byte-identical to sync: Rust calls
    `projects::edits::normalize_task_hide_tag(line, false, true)`. The
    cycler mirrors it. PP22 pins the bytes.
  - Nothing else changes except a Ready recover-rank landing, which
    writes `[unblocked::]` when freshness.md §5's WRITE rule applies,
    and a pick, which stamps `[fresh:: today]` and clears
    `[unblocked::]` / `[keeps::]`. No schedule, no `[id::]` /
    `[dependsOn::]`. `^prj` already has its block ID, so nothing is
    minted.
- **Day file.** When picked, one `<indent>- [[N#^prj]]` bullet, placed
  per §12.3. The link form follows §12.4, so it is never `[[#^prj]]`.
  Unpicked pull-ins insert nothing.

**Reporting** (additive, capture schema v1)

- Every `unblocked[]` and `still_blocked[]` row carries
  `trigger: "dependency" | "project_empty"`. Every existing row says
  `"dependency"`; a missing key means an older bob. Pull-in rows say
  `"project_empty"`.
- `unblocked[]` rows carry `hide_removed` (bool).
- The row text of a project row is the post-write description with
  `#prj`, `#hide`, and `#prj_is_blocked` dropped (display only,
  token-bounded).
- `unblocked_by` lists `preds(R)`.
- **Human output (Rust).**
  - A pull-in that linked R uses `linked` / `would link`.
  - A pull-in with no link and no status change uses `surfaced` /
    `would surface`.
  - Every project row puts `· project has no open tasks` before any
    reason suffix.
  - Offered pull-ins appear as numbered `offer N` rows under
    `Project finished`.
- **Notice text** (cycler `successorNoticeText`, nav fallback, Mac
  notification line).
  - One linked pull-in:
    `🔓 Next in FIX: Ship the outcome! · project has no open tasks`.
  - Surfaced only:
    `🔓 Surfaced: Ship the outcome! (Ready) · project has no open tasks`.
  - Mixed notices keep §12.6's count forms, and a picked pull-in
    counts as linked.
  - Only existing glyphs are used.
- **Nav `Unblocked` card.**
  - Project rows get a muted `no open tasks` chip after the lane pill.
  - The title is `Project empty` when every row is a project row,
    otherwise `Unblocked`.
  - Still-blocked project rows add `· no open tasks`.
- **Bob Mac Capture** numbers pull-in offers on the preview cards and
  includes them in the in-panel choice step. The app stays a thin
  client: bob computes the offer and writes the pick.

**Undo (Obsidian)**

The successor receipt also stores R's full pre-edit line. A same-day
Ctrl+Enter reopen of a predecessor that owns the row does two things,
as long as R's current line is still the line the pass wrote:

- takes back R's picked link, as §12.9 does today;
- restores R's whole line (status, `#hide`, and freshness fields).

Rust has no reopen take-back, as today.

**Interplay**

- **`bob projects sync`.** After a pull-in it changes nothing for N
  (same predicate). When Bryan then adds a task to N, sync re-adds
  `#hide`. R stays Next with its link under sticky lanes, and Alt+N
  releases it, or Bryan closes R.
- **`bob task reconcile`.** A linked `[*]` R is stable. If N later
  becomes Blocked, §13.5 consumption removes R's link.
- **Freshness / walk.** Unpicked recover-rank landings write
  `[unblocked::]` per §12.4. Picks stamp `[fresh:: today]`. A visible
  R walks in the PROJECTS tier as today.
- **Multi-item drafts.** SL20's net pass drops any pull-in row, linked
  or not, whose R is no longer open in the final staged text.

### 12.11 PP — project pull-in vectors

Outcomes of the shared project pull-in rule (§12.10). A row that
expects a link means the `^prj` is **offered** (`project_finished`) and
**linked when picked**. Tests pass a select-all selection unless a row
says otherwise. Rust tests run them through capture (`!` and close);
cycler tests run them through the pure helpers. Copy the rows you
implement into tests, citing this section in a comment.

| # | Situation | Outcome |
| --- | --- | --- |
| PP1 | N has one open task A, linked in FIX; R is ` ` with `#hide`; close A | R is offered (`project_finished`); when picked, linked right after A's bullet; ` `→`*`; `#hide` removed regardless; `trigger: project_empty`; `hide_removed: true`; `unblocked_by: [A]` |
| PP2 | A and B are open; close A | nothing |
| PP3 | B is `[?]` | nothing (Blocked tasks are remaining work) |
| PP4 | B carries `#hide` | pull-in |
| PP5 | B is fenced | pull-in. B is blockquoted or custom `[>]` → nothing |
| PP6 | catalog with an open child row (including ⚠️), or no catalog and a legacy line with a child lacking ✅/❌ | nothing (both are open). Only ✅/❌ children → pull-in |
| PP7 | future project `scheduled` on `^prj` | `still_blocked{reason: scheduled}` with the date; `trigger: project_empty`; R byte-identical |
| PP8 | R has an open prerequisite on its Depends-On line | `still_blocked`; R byte-identical |
| PP9 | R already linked today | no new link; ` `→`*`; `#hide` removed; `already_planned` |
| PP10 | A not planned today | offered at the implicit destination; `#hide` removed regardless; linked when picked. No implicit destination → `no_destination`, surfaced, no offer |
| PP11 | `plan.link_unblocked: false` | no offer; `#hide` removed; `disabled`; status unchanged |
| PP12 | R is `[/]` | linked; stays `[/]` |
| PP13 | R is `[*]`, visible and already linked | no write, no row |
| PP14 | A has no `[id::]` | the gate does not suppress the pull-in, and the dependents snapshot is not built |
| PP15 | a dependency successor D and R in one gesture | **retired.** The breaker is deleted. D is a `hand_off` offer and R is a `project_finished` offer; both offered, linked when picked (SO) |
| PP16 | `x` completes embedded A | R joins the closing target (continuation, same-name entry, or created placeholder) |
| PP17 | R depends on A through a legacy internal Depends-On line | one row, and the pull-in wins over `project_task` |
| PP18 | cycler cancel of A | no link; `#hide` removed; `cancelled` |
| PP19 | same-day reopen of A (Obsidian) | R's link taken back and R's line restored byte-for-byte |
| PP20 | terminal project, two `^prj`, N under `done/`, a canonical daily note, or N with a sync scan issue (e.g. two inline dates on `^prj`) | nothing |
| PP21 | draft `!N:a !N:b` | only the second item reports R. Draft `!N:b !N:prj` → the net pass drops R's row |
| PP22 | `#hide` bytes via `normalize_task_hide_tag(line, false, true)` | `- [ ] #task #prj Ship it! #hide ^prj` → `- [ ] #task #prj Ship it! ^prj` (pull-in then writes `[*]`); `- [ ] #task #prj Ship it! #hide [priority:: high] ^prj` → `- [ ] #task #prj Ship it! [priority:: high] ^prj`; `- [ ] #task #prj Ship it! #hidden #hide ^prj` → `- [ ] #task #prj Ship it! #hidden ^prj` (`#hidden` untouched) |
| PP23 | after a pull-in, `bob projects sync --dry-run` | reports no change for N |
| PP24 | closing P in another note when R depended only on P and N is empty | R offered (`project_finished`); when picked, linked after P's bullet. If N is not empty → `project_task` (unchanged) |
| PP25 | R is `[?] … #hide` and depends only on P in another note. N's only other open task is `[?] #prj_is_blocked #hide`. Close P (planned today) | R offered; when picked, linked after P's bullet: `[?]`→`[*]`, R's `#hide` removed regardless. The hidden resident is folded (recover only, no offer) and loses `#prj_is_blocked`. It gets no `[unblocked::]` (it is still hidden, UB6) |
| PP26 | R carries `[scheduled:: <today or past>]`; N's only other open task B carries `#hide`. Close A | nothing (B is remaining work under the dated recount). With no project date → pull-in |
| PP27 | R `[?]` with `[fresh::]`, not planned today, last blocker closed | unpicked: `' '`, `#hide` removed, `[unblocked:: today]` written, offered at implicit destination (`not_selected` if unpicked). Picked → `[*]`, `[fresh:: today]`, no `[unblocked::]` (UB4) |
| PP28 | leftover frontmatter future `scheduled` on N with an open `^prj` | `still_blocked{reason: scheduled}`, R byte-identical |
| PP29 | K (`parent: "[[N]]"`) is the only open sub-project on N's marker line, and N has no other remaining work. K's `^prj` is linked in FIX; close it via its link | N's R is offered (`project_finished`); when picked, linked right after K's bullet: ` `→`*`, `#hide` removed regardless, `trigger: project_empty`, `unblocked_by: [K ^prj]` |
| PP30 | N's marker lists another open child, or N has a remaining task | nothing |
| PP31 | K has no `parent:`, or it is unresolvable, ambiguous, or not a project | nothing |
| PP32 | R carries `#prj_is_blocked` (N inherits), under any trigger | `still_blocked{reason: project, project: parent(N)}`, `trigger: project_empty`; R byte-identical |
| PP33 | K's `^prj` not planned today; cycler cancel (Alt+[) of K's `^prj` | offered at implicit destination (or `no_destination`); cancel → `cancelled`, surfaced only, never offered |
| PP34 | after a PP29 pull-in, `bob projects sync --dry-run` | changes only N's marker entry for K (→ `~~[[K]]~~ ✅`), never N's `#hide` |
| PP35 | draft `!K:prj !N:prj` | the net pass drops R's row |
| PP36 | row text of a project row whose R carries `#prj_is_blocked` | drops `#prj_is_blocked` with `#prj` and `#hide` (token-bounded) |
| PP37 | N's only other open task is in its [idea note](idea-notes.md). Close N's last live task or its last sub-project | nothing. Closing that parked task → pull-in |

### 12.12 SO — successor offer vectors

Outcomes of the successor-offer rule (§12) that the SL and PP tables do
not already pin. Implementations copy the rows they implement into
tests, citing the vector id in a comment. Select-all is the default
selection unless a row names another.

| # | Situation | Outcome |
| --- | --- | --- |
| SO1 | close `sase.md` `^bar`; `sase_foo.md` `^prj` depended only on `^bar` and still has two open residents (`[?]` or `[ ]`, `#ref` included) | both residents offered under the `project` group; `^prj` is the group header, not a choice; pick one → minted id if missing, `[*]`, `[fresh:: today]`, `[unblocked::]` cleared, linked under `^bar`'s entry; the other recovers, `not_selected`, no mint |
| SO2 | 11-way fan-out from one gesture | 11 `hand_off` offers, zero pre-checked, no breaker, no cap |
| SO3 | pick all | every selectable offer linked, raised to Next, minted as needed, stamped |
| SO4 | pick none / Esc | recovery stands; no minted IDs; no successor-only placeholders; each offer `not_selected` |
| SO5 | pick a subset | only those rows linked; the rest `not_selected` |
| SO6 | stale, unknown, or out-of-range pick (`--pull-in` key/number) | teaching error, write-free; lists current offers |
| SO7 | a resident that is also a direct dependent | one row, `hand_off` |
| SO8 | stale `[ ]` resident with no own remaining reason | offered even though status is unchanged until picked |
| SO9 | resident still has an open prerequisite or future date | muted unselectable row in `still_blocked[]` with `project`; `#prj_is_blocked` stripped (PDC3) |
| SO10 | resident carries `#hide` | recover only; folded into the project group's hidden count |
| SO11 | resident already live-linked today | recover to derived rank; folded into the already-planned count |
| SO12 | `x~K` drops D's link in the same close that completes P | D's offer removed (`already_planned`); recovers to `[ ]` |
| SO13 | later item in a draft completes, links, re-blocks, or drops an offered task | that offer is dropped (net). Later item adds open work to N → N's `project_finished` offer is dropped |
| SO14 | unplanned predecessor; one open timed entry (else first open entry) | offered at the implicit destination; `entry_role: implicit`, `fallback: true` |
| SO15 | unplanned predecessor; no day file, no `## Pomodoros`, or no open entry | recover, `no_destination`, no offer |
| SO16 | unplanned predecessor; two open timed entries | recover, `no_destination`, no offer |
| SO17 | emptied-project pull-in, unpicked | `#hide` removed; no link; `not_selected`; `project_finished` |
| SO18 | parent-project pull-in (trigger c), unpicked | `#hide` removed; no link; `not_selected`; `project_finished`. Picked → linked after K's `^prj` bullet |
| SO19 | `plan.link_unblocked: false` | recover only; `disabled`; no offers; emptied `^prj` still loses `#hide` |
| SO20 | pick freshness bytes | `stamp_fresh` / `applyFreshStampLine`; `[fresh:: today]`; `[unblocked::]` and `[keeps::]` cleared. Unpicked Ready recover keeps the WRITE rule |
| SO21 | walk-landing close (cycler/nav) | picker holds the gesture lock; after it settles (including Esc) the walk advances exactly once; PRE/POST boundary unchanged |
| SO22 | double Ctrl+Enter (cycler/nav) | ignore Enter carrying modifiers, key repeats, and presses within ~350 ms of opening; the picker is not applied |
| SO23 | per-row destination override (Obsidian only) | Ctrl+Shift+Enter opens the Pomodoro link picker; pick returns `{kind: "existing", entryLine, entryText} \| {kind: "new", name}` with the row; cycler inserts there |
| SO24 | N has open rows in R's catalog, or open legacy children when no catalog exists | one muted count line; descendants untouched (PDC5) |
| SO25 | empty selection on ↵ | applies the highlighted row when none are marked; Esc means none |
| SO26 | `bob capture` without `--pull-in` | recover; numbered `offer N` rows; `not_selected`; never prompts; never auto-links |
| SO27 | `--require-pull-in-choice` with offers and no `--pull-in` | write-free; `{"ok": false, "code": "pull_in_choice_required", "error": "…", "pull_in": {…}}`; exit 1 |
| SO28 | cancelled close (cycler) | recover only; never offer |
| SO29 | `all` / `none` with zero offers | no-op |
| SO30 | picked row became Blocked or was linked meanwhile | refused per row; never satisfied by linking its prerequisites |
| SO31 | `#ref` and inbox residents of an unblocked project | offered (SO1 includes them) |
| SO32 | 20-way fan-out | all 20 reachable; grouping and a filter; nothing pre-checked |
| SO33 | a vault-sync conflict copy under `_conflicts/` repeats a dependent (or an open twin of the prerequisite) of the closed task | offered once, from the live note; the copy is never offered, recovered, linked, minted, or written, and its twin never keeps the prerequisite open |

### 12.13 Obsidian picker API

Nav exposes `api.successors` on the frozen navigation-hotkeys api
object (§9). Feature-detect `api.successors?.version >= 1`.

```js
successors: {
  version: 1,
  pick(model) → Promise<{picks: [{key, destination?}]} | null>
}
```

- `pick` never rejects. `null` means none (Esc, click outside, unload,
  or a second call while one picker is already open).
- One picker at a time: a second call while one is open resolves
  `null`.
- `destination` on a pick is the per-row override: `Ctrl+Shift+Enter`
  on the marked (or highlighted) rows opens block-id-prompt's Pomodoro
  link picker (`api.pomodoroLinkPicker` v1: `pick()` resolves
  `{kind: "existing", entryLine, entryText, title} | {kind: "new", name} |
  null`, never rejects, one picker at a time) and records the choice on
  those rows, shown as `→ NAME`; a cancelled pick changes nothing, and
  the hint is hidden when the picker is unavailable. The cycler inserts
  an overridden pick at the existing open entry verified by entry line +
  text preimage (a moved or closed entry fails that row loudly) or, for
  a new name, at a created `- [ ] () — NAME` placeholder in the same
  position block-id-prompt uses for new entries (an open same-name entry
  wins the race); created entries join the reopen receipt.
- The cycler plans without a selection, awaits `pick(model)` when
  offers exist, re-reads the daily note and affected notes, re-plans
  with the selection, and applies. The re-plan still anchors on the
  pre-gesture day: the fresh text with a closed Pomodoro's headline
  restored, so a Pomodoro-line close keeps its `closing` anchor.

**Model shape (v1)**

```js
{
  title: string,
  predecessors: [{ notePath, blockId, text }],
  groups: [{
    group: "hand_off" | "project" | "project_finished",
    header: string,           // "Hand-offs" / project ^prj text / "Project finished"
    project?: string,         // vault-relative path of N
    rows: [{
      key: string,
      text: string,
      notePath: string,
      status: string,
      destinationLabel: string,
      needsBlockId: boolean,
      selectable: boolean,
      mutedReason?: string,
    }],
    folded?: { hidden: number, alreadyPlanned: number, subProjects: number },
  }],
  budget?: { links: number, max: number },  // plan meter; warns, never refuses
}
```

**Picker API v2 (keep-moving).** Nav bumps `api.successors.version` to
`2`. Groups may be `keep_moving` and carry `caption` and `tag`:

```js
{
  title: string,  // "Keep ‹N› moving" / "Keep 2 projects moving" when only keep_moving groups
  predecessors: [{ notePath, blockId, text }],
  groups: [{
    group: "hand_off" | "project" | "project_finished" | "keep_moving",
    header: string,   // "Hand-offs" / project ^prj text / "Project finished" / "Keep ‹N› moving"
    caption?: string, // keep_moving why caption (§12.15)
    tag?: string,     // keep_moving contrast tag (§12.15)
    project?: string,
    rows: [{
      key: string,
      text: string,
      notePath: string,
      status: string,
      lane?: string,  // "Pending" | "Next" | "Ready" | "Blocked"; every surface shows the lane name
      destinationLabel: string,
      needsBlockId: boolean,
      selectable: boolean,
      mutedReason?: string,
    }],
    folded?: { hidden: number, alreadyPlanned: number, subProjects: number,
               blocked?: number, scheduled?: number },
  }],
  budget?: { links: number, max: number },
}
```

- `normalizeSuccessorPickerModel` accepts the `keep_moving` group,
  optional `caption` and `tag`, folded `blocked` and `scheduled`, and an
  optional row `lane`. Unknown groups are still dropped. Rows show the
  lane name for every group, deriving it from `status` when `lane` is
  absent, so the raw symbol is never shown.
- The cycler offers keep-moving groups only when
  `api.successors.version >= 2`. It must never hand an older nav a group
  it would drop.
- v1 models render exactly as before.

**Picker API v3 (relation successors).** Nav bumps
`api.successors.version` to `3`. A `relation` group adds `header`,
`caption`, `tag`, and `foldText`; `after: {notePath, blockId, text}`;
`event: "parked"|"done"`; and `label`. `folded` may include
`alreadyStarted` and `waitsFor`. A row may carry `suffix` (several
triggers) and `reason` (a second reason), on any group. The relation
group header icon is `link-2`; its accent stays neutral. When all groups
are relational, the modal title is the model title and the icon is
`link-2`. Unknown groups are still dropped, and v1/v2 models render as
before.

The cycler offers relation groups only when
`api.successors.version >= 3`. A missing or older picker means no
relation group is planned; the managed Done or park gesture still
succeeds.

**Picker API v4 (offer verdicts).** Nav bumps `api.successors.version` to
`4`. Offer rows may include Bob's `close` descriptor. `pick()` resolves
`{picks: [{key, destination?}], closes: [{key, outcome: "done"|"cancelled",
reason?}]}` or `null`. `null` still means no commit. A result with no picks
and one or more closes is a commit, not `null`; the cycler applies both
arrays in the same gesture. Rows without `close` keep the v3 presentation
and cannot receive a verdict. The cycler attaches descriptors only when
`api.successors.version >= 4`; an older picker keeps today's behavior.

**Picker API v5 (jump successor).** Nav bumps `api.successors.version` to
`5`. A model opts in with `jump: {supported: true}`. `Ctrl+J` toggles a
single offer key without changing the highlight or its verdict. `pick()`
resolves `{picks: [{key, destination?}], closes?: [{key,
outcome: "done"|"cancelled", reason?}], jump?: {key}}` or `null`.
A jump-only result is a commit, not `null`; it may contain an empty
`picks` array. The caller keeps the pin independent from verdicts and
marks, then focuses that offer after all writes land. On a `]s` landing,
that landing parks the walk at the closed row's neighbour instead of
advancing; focusing the pinned task never stamps it. Models without the
capability keep the v4 behavior.

**Picker API v6 (requirements on the successor card).** Nav bumps
`api.successors.version` to `6`. A model adds one `requirements` group
per eligible closing owner, placed first on the card before every
task-offer group, with the normative wire shape in §12.25: `group:
"requirements"`, the `kind: "requirements"` discriminator, the opaque
snapshot-bound `owner` (including `key`), canonical `copy` (`title`,
`scope`, `why`, `history`, `footer`, `hint`, `glyph: "requirement"`), and one row
per Pending req in document order carrying the `offer` envelope, `req`,
and bob-authored `consequences`. The card resolves the §12.25 verdict
model on those rows — Met (the default, writes nothing), Drop, Carry,
and Carry plus pull-in — through the same result shape, and a jump pin
on a requirement row stays navigation only resolved per §12.25. The cycler attaches requirement
groups only when `api.successors.version >= 6`; an older picker keeps
the v5 card and the close still succeeds with every Pending req Met.
Navigation picker v6 consumes this protocol when available; older picker
versions continue to close with every Pending requirement treated as Met.

**Notice API v2 (keep-moving).** `api.notice.version` is `2`.
`buildUnblockedNoticeModel` reads an optional `keep_moving` row array.
When every row is keep-moving, the card title is `Keep ‹N› moving` with
⏭ in the glyph slot; in a mixed card, keep-moving rows render after the
others with the `keeps ‹N› moving` chip. The fallback text matches the
§12.15 copy table.

**Notice API v3 (relation successors).** Nav bumps `api.notice.version`
to `3`. `buildUnblockedNoticeModel` reads optional `relation_successors`
and `relation_held` rows. An all-relation notice uses `‹Label› “‹T›”`
as its title, 🪢 and the neutral `is-relation` style. Mixed notices add
a `‹label› “‹T›”` chip. The receipt reads `✓ ‹T›` for done and
`‹T› parked` for parked. Held-only and unavailable checks use the muted
copy from §12.18. Older payloads still render as before.

### 12.14 CLI selection

`-p, --pull-in <PICKS>` on `bob capture` (alphabetical between
`--no-ref` and `--route`; short alias `-p`). `PICKS` is `all`, `none`,
or a comma list of offer numbers and/or keys. Numbers index the
numbered offers the same command reports without a selection. An
unknown, stale, or out-of-range pick is a teaching error that writes
nothing and lists current offers. `all` / `none` with zero offers is a
no-op.

Offer verdict flags are additive to `-p` (alphabetical by long name;
`-k` sits between `--cancel-offer` and `--complete-offer`):

```text
  -X, --cancel-offer <N|KEY>[=REASON]  Cancel one offer; REASON goes to its Cancel Log. Repeatable, one pick per flag
  -k, --carry <PICKS>                  Carry requirement(s) as own tasks; PICKS is a comma list. Repeatable
  -x, --complete-offer <PICKS>         Mark offer(s) Done or acknowledge requirement(s) as Met; PICKS is a comma list. Repeatable
  -j, --jump-offer <N|KEY>             Focus this offer or requirement after the capture (any verdict); one pick
```

Hidden internal `--req-choice` (no short alias; internal subprocess
argument, absent from `--help`) marks a client req-aware: requirements
are numbered first on the shared card. The normal CLI is req-aware
without either flag. Hidden internal `--require-pull-in-choice` (below)
without `--req-choice` is the legacy client: it keeps offer-only
numbering, omits requirement groups from `pull_in.groups`, and leaves
every Pending req Met. Row kind decides what a flag means (§12.25):

| Flag | Requirement row | Offer row |
| --- | --- | --- |
| `-k, --carry` | Carry (own task, unlinked) | refused |
| `-p N\|KEY` | Carry plus pull-in (own task, linked, raised Next) | pull in |
| `-X N[=why]` | Drop (`[-]`, optional Cancel Log) | cancel |
| `-x N` | explicit Met (acknowledgement, no req bytes) | complete |
| `-j N\|KEY` | jump pin (navigation only) | jump pin |

All five options accept the numbered card rows or stable opaque keys.
`-k`, `-x`, and `-X` are repeatable; `-j` selects one row. `-X`
addresses one row per occurrence and splits on the first `=`; commas in
its reason are literal. A verdict is an explicit pull-in choice for
`--require-pull-in-choice`. `-p all` selects every selectable offer
that has no verdict and never selects a requirement row. Selecting one
row for pull-in and Done/Cancel, selecting it for both Done and Cancel,
or combining `-k` and `-p` on the same requirement is the write-free
teaching refusal `offer_verdict_conflict`; the refusal lists current
rows and eligibility. An ancestor Drop or Carry owning a branch while a
descendant carries its own explicit verdict is `req_verdict_overlap`.
A stale keyed replay of an edited or reordered card is
`req_close_stale` with a `current` recovery payload for the fresh card.
Unknown, stale, or ineligible verdict targets are also refused before
any capture write. Numbers address the current command's probe only;
clients holding a card submit its opaque keys, including for the jump
pin. `-j` alone is never an acknowledgement: with both handshake flags,
`-p none` or an explicit req verdict acknowledges, and a pin does not.

`-j, --jump-offer <N|KEY>` selects one card row by the same numbered
card list or stable key — an offer row or a requirement row (§12.25).
It is navigation only: it does not pull in the task, change a verdict,
or count as the explicit choice required by
`--require-pull-in-choice`. Use `-p none -j N` to leave the row open and
focus it. The selected row's outcome is reported as `pulled_in`, `done`,
`cancelled`, or `left`. Unknown, stale, and out-of-range selectors,
including any selector when no card rows exist, refuse write-free with
exit 2 and `code: "offer_jump_stale"`; the JSON includes `pull_in` and
the current flat `offers` list.

Hidden internal `--require-pull-in-choice` (no short alias; internal
subprocess argument, absent from `--help`): when offers exist and no
`--pull-in` was given, write nothing and fail with

```json
{"ok": false, "code": "pull_in_choice_required",
 "error": "this capture has successor offers; pass --pull-in",
 "pull_in": {"supported": true, "offer_count": 2, "choice": null,
             "picked_count": 0}}
```

Same exit status (1) and shape conventions as any `ok: false`
refusal with a `code`. `code` appears on this refusal;
every other capture failure omits it. Offers from a project
note created by `@route:id@` take part in the refusal, the flat `offers`
payload, and the pick validation like any other offer, and the refusal
writes neither the project note nor the daily note.

Human output: numbered `offer N` rows under group headers (a project
created by capture's `@route:id@` prints `New project <basename>`), with
requirement groups first per §12.25. A dry-run
hint shows `-p 1,2 · -p all`; when an unresolved offer supports Done or
Cancel, it appends `· -x N done · -X N[=why] cancel`; a requirement
group prints its own hint line `-k N own task · -X N[=why] drop · -p N
pull in`. A real run without a pick says the
offers were not pulled in and names Obsidian / Bob Mac Capture /
Ctrl+Shift+Enter as the way to link later.

Card-resolved rows are removed from inbox-route candidates before the
required-choice check and before numeric route selectors are applied. An
explicit keyed `-i KEY=destination` answer for a row resolved by `-x` or
`-X` remains the write-free `offer_verdict_conflict`; numeric selectors
index the filtered candidate list and are stale when no candidate remains.

### 12.15 Keep-moving offers (leaf projects)

When any managed Done gesture closes the task behind a leaf project's
last live Task Link in today's Pomodoros, Bob offers that project's
ready tasks as successors in one picker. The picker says plainly why it
appeared and that the rows are not dependents. Rust and the JS cycler
apply one rule, pinned by the shared vectors in §12.16–§12.17.
Obsidian, `bob capture`, and Bob Mac Capture present it with one copy
and visual system. See the Leaf Project term in
[Glossary](reference/glossary.md#leaf-project) (generated).

**Vocabulary**

- **Leaf project.** A project note that is **not its own root parent**.
  Leafness is computed with the R2 root-parent walk
  ([pomodoro-homes.md R2](pomodoro-homes.md#r2-root-parent)) on the note
  tree and never stored. The rule:
  - A top-level project, a project marked `root: true`, and an orphan
    project (no project or area above it) are roots, so they are never
    leaves.
  - A sub-project at any depth without `root: true` is a leaf.
  - "Leaf" names the reporting role, not the tree position, so a leaf
    project may have sub-projects of its own.
  - A task's `[root::]` field never changes its note's leafness.
  - Areas, daily notes, inbox files, `done/` archives, and terminal
    projects are never leaves.
- **Keep-moving offer.** A successor offer in the new group
  `keep_moving`, with the new row trigger `last_planned`. It offers a
  ready task of a leaf project N because this gesture closed the task
  behind N's last live link today. **It is never a dependent**, and
  every surface says so.
- **Live link.** The existing §12 term: an unstruck Task Link sub-bullet
  (plain, embed, or `#`-deferred) under an open `[ ]` entry of today's
  `## Pomodoros`. Planned `()` placeholders are open entries.

**Trigger (both engines, every managed Done gesture)**

Read the trigger on the **same baseline §12.2 uses for anchors**:
today's day text before this gesture strikes, moves, retires, or drops
anything, but after any explicit link step of the same item. Read note
statuses from the staged post-gesture text.

```text
C = tasks this gesture moved open → Done (roots + closed embedded subtasks)   (§12.2)

For each note N that holds some c ∈ C:
  K1  N is a project note that sync recognizes: outside done/, non-terminal, exactly
      one open ^prj R, no scan issue (the §12.10 recognition)
  K2  LEAF(N): the R2 root parent of N is not N        (Rust: HomeResolver::resolve_note)
  K3  PRED(N) = { c ∈ C : c lives in N, c ≠ R, c has a block ID, and c has its OWN live
                  link on the baseline }               — must be non-empty
  K4  no live link on the baseline targets an OPEN task of N outside C
      (the ^prj R counts as open N work; links to tasks already closed do not count;
       links to tasks in N's sub-projects do not count — residence is N only)
  K5  R ∉ C, and R is not Blocked: no own open prerequisite, no future SCHED(N), no
      #prj_is_blocked
  K6  N is not EMPTY(N) (§12.10). An emptied N is a project_finished pull-in instead.
  K7  this gesture produced no `project` group and no `project_finished` row for N
  K8  plan.link_unblocked and plan.keep_moving are both true, and the close is not a
      cancel
⇒ N opens a keep_moving group with PRED(N) as its predecessors (`unblocked_by`)
```

N's [idea note](idea-notes.md) counts as part of N here. A task "in N" may
sit in either note, in `C`, K3, K4, and the offered residents alike.

Two consequences follow from the baseline:

- A link that this same close carries forward (an incomplete task in a
  closed Pomodoro) keeps N planned, so nothing is offered.
- A link that this close drops with `x~K` also blocks the trigger: the
  drop wins, exactly as in §12.2.

A task closed outside its link still triggers, for example with
Ctrl+Enter in its own note or with Alt+] into Done, provided its own
live link exists.

**Never triggers:**

- cancel of any kind (nav cancel, Alt+[ into Cancelled, capture cancel
  labels);
- reopen;
- raw checkbox clicks;
- `bob task reconcile` / hooks;
- `x*` parks; no keep-moving offers run, though relation successors may be offered (§12.18);
- Ctrl+Enter on a Depends-On line;
- capture's `@route:id@` project creation, which closes nothing.

This excludes only keep-moving offers; a parked task may still produce
the relation event in §12.18.

**Offer set**

For a triggered N, classify every open `#task` line of N on the staged
post-gesture text, other than R and C:

| Resident | Outcome |
| --- | --- |
| a direct dependent offered as `hand_off` by this gesture | stays in `hand_off` (dedup: hand_off > relation > project > project_finished > keep_moving) |
| `[?]`, or own open prerequisite (`task_dependency_states`), or `#prj_is_blocked` | folded: `blocked` |
| `scheduled` after today | folded: `scheduled` |
| whole-token `#hide` | folded: `hidden` |
| `[ ]` Ready, `[*]` Next, `[/]` Pending, none of the above | **offered** (see `offer_lanes`) |
| custom or unknown mark | ignored |

Offer Pending, Next, and Ready residents. **Order:** lane in pull order
(Pending → Next → Ready, as in `decisions:task-lanes-are-sticky`),
then line in N.

The remaining rules for the offer set:

- **What gets offered.** `#ref` tasks, nested subtasks, and recurring
  tasks whose occurrence is today or past are offered like any resident.
  Residents of N's sub-projects are never offered.
- **Already planned.** By K4 no N resident is live-linked, so there is no
  `already_planned` fold.
- **No selectable rows.** When no row is selectable, the group is omitted
  entirely: no picker, no notice, and no JSON group. This is silence, as
  §12.6 requires.
- **Prerequisite checks.** A candidate that carries a non-empty
  `[dependsOn::]` needs the vault-wide dependents snapshot to prove its
  prerequisites are closed. Build the snapshot only in that case, using
  the §12.10 gate pattern. If it is unavailable, fold those candidates
  as `blocked`, because Bob must never offer a task it cannot prove
  unblocked.
- **Keys, numbering, selection, picks.** These reuse §12.2 KEYS, the
  existing numbering (`n`), and SELECTION.
  - Ordering puts `keep_moving` after every other group, including
    `project_created` rows. Within the group, rows sort by anchor ledger
    position, then note path, then the lane order above.
  - Destination follows the §12.3 anchors over PRED(N): `slot` places
    the row right after the closed task's bullet, and `closing` is used
    for Pomodoro closes. D7 type routing applies as for any offer,
    through `route_successor_offers` and its JS twin. K3 guarantees an
    anchor, so there is no implicit fallback.
- **Picks** write exactly like a picked `hand_off`:
  - `' '` → `'*'`; `'*'` and `'/'` stay, so Pending is never demoted;
  - mint a missing block ID;
  - stamp `[fresh:: today]`, clearing `[unblocked::]` and `[keeps::]`;
  - insert the plain Task Link.
- **Unpicked rows.** Nothing is written: no recovery, no `[unblocked::]`,
  no mint.
- **Re-validation.** A picked row that has since become Blocked, linked,
  or closed is refused per row (SO30).
- **Multi-item capture drafts** extend the SL20 net pass:
  - a later item that links, completes, re-blocks, or drops an offered
    task drops that row;
  - a later item that links any open N task, or closes R, drops N's whole
    group.
  - The net pass tracks item order. Links the originating close picked
    never invalidate their own group, so several picks in one group all
    survive, and a later duplicate link of a row that close already picked
    changes nothing. Only a later item's links count against the group.
  - Net reporting changes reporting, never files: a dropped group's picks
    stay linked and stamped, but they and their folded counts are no
    longer reported as keep-moving. A group left with no selectable row is
    silent.

**Reporting (additive; capture JSON stays schema version 1)**

- The `keep_moving` array (§12.5) uses the exact `unblocked[]` row shape
  with `trigger: "last_planned"`, `offer.group: "keep_moving"`,
  `unblocked_by` = PRED(N), and `not_linked: "not_selected"` when
  unpicked. Keep-moving rows never appear in `unblocked[]`.
- `pull_in` `offer_count` and `picked_count` include keep-moving offers.
  `groups` gains one entry per group with the additive `blocked` and
  `scheduled` folded keys. The `pull_in_choice_required` refusal and its
  flat `offers` payload include keep-moving offers.
- In Pomodoro block diffs, an added line that is a surviving keep-moving
  pick gets `reason: "keep_moving"`; dependency picks keep `"unblocked"`.
- `TaskBlockRole` gains `KeepMoving` (`"keep_moving"`).
- Dry-run JSON equals real-run JSON with the same flags. This is additive
  JSON, so commits do not need `!`.

**Copy and visual system (identical on every surface)**

‹N› is N's note stem, and ‹T› is the predecessor's cleaned text,
truncated to 48 characters with `…`. Keep-moving surfaces always lead
with **why** and always say **not dependents**. They never use 🔓 or the
word "unblocked". Their glyph is **⏭**:

- emoji/text: ⏭;
- Obsidian lucide: `skip-forward`;
- Mac SF Symbol: `forward.end.fill`.

They use the existing **Next** status colour token, because picks land in
Next. No new hex values are added.

| Element | Copy |
| --- | --- |
| Group title | `Keep ‹N› moving` |
| Why caption, one predecessor | `✓ ‹T› was the last ‹N› task planned today` |
| Why caption, k ≥ 2 predecessors | `✓ ‹T› and k−1 more were the last ‹N› tasks planned today` |
| Contrast tag | `ready in ‹N› · not dependents` |
| Fold line (omit zero parts) | `2 blocked · 1 scheduled later · 1 hidden` |
| Picker title, only keep_moving groups | `Keep ‹N› moving` / `Keep 2 projects moving` (else the existing title) |
| Notice, one pick | `⏭ Next in FIX: Ship the badge renderer · keeps ‹N› moving` |
| Notice, several picks | `⏭ 2 linked → FIX · keeps ‹N› moving` |
| Notice, mixed with dependency rows | existing 🔓 forms; keep-moving picks count as linked |
| Notice, nothing picked and nothing else to say | silence |
| Nav card title, every row keep_moving | `Keep ‹N› moving` with ⏭ in the glyph slot |
| Nav card row chip in a mixed card | `keeps ‹N› moving` |
| CLI group header | `Keep N moving · ‹T› was its last task planned today (ready tasks, not dependents)` |
| CLI linked suffix | `· keeps N moving` |
| CLI fold row | `not offered  2 blocked · 1 scheduled later · 1 hidden` |
| Mac capsule / section | `Keep moving` / `Keep ‹N› moving` |
| Mac notification line | `⏭ Pulled in 1 · keeps ‹N› moving` |

Rows on every surface show the lane name (`Pending`, `Next`, `Ready`,
`Blocked`) and never a raw status symbol.

**Obsidian picker (only keep_moving groups):**

```text
┌──────────────────────────────────────────────────────────────────────┐
│ ⏭  Keep ‹sase_badges› moving                                          │
│ [ Filter tasks, notes, and groups                                  ]  │
│ ┃ Keep ‹sase_badges› moving        ready in sase_badges · not dependents │
│ ┃ ✓ Draft the badge spec was the last sase_badges task planned today  │
│ ┃ □ Ship the badge renderer                                           │
│ ┃   sase_badges · Pending · → FIX                                     │
│ ┃   Wire badges into the README                                       │
│ ┃   sase_badges · Next · → FIX                                        │
│ ┃ □ Write badge docs                                                  │
│ ┃   sase_badges · Ready · → FIX · needs ^id                           │
│ ┃   2 blocked · 1 scheduled later · 1 hidden                          │
│  plan 6/10 → 7/10                                                     │
│  Tab toggle and move · Ctrl+A mark group · ↵ pull in · Esc none        │
└──────────────────────────────────────────────────────────────────────┘
```

The `┃` rule is a left accent in the Next token. In a mixed picker the
keep_moving group renders last, below `Hand-offs` and the project
groups, with the same heading, caption, and tag. Its contrast with the
dependents above is the point.

**Obsidian card after a pick:**

```text
┌──────────────────────────────────────────────────────────────────┐
│ ⏭  Keep ‹sase_badges› moving   1 → FIX      ✓ Draft the badge spec │
│  ＋ Ship the badge renderer                           [ Pending ]  │
│ ──────────────────────────────────────────────────────────────── │
│  (plan 7/10 · 7/10)  (Alt+N releases)                             │
└──────────────────────────────────────────────────────────────────┘
```

**`bob capture` human output:**

```text
✓ completed [*] → [x] Draft the badge spec  sase_badges.md ^draft-spec
  ledger  Task Link struck in FIX · 2026/20261101.md
  Keep sase_badges moving · Draft the badge spec was its last task planned today (ready tasks, not dependents)
  offer 1  Pending Ship the badge renderer  sase_badges.md ^ship-renderer → FIX
  offer 2  Next Wire badges into the README  sase_badges.md ^readme-badges → FIX
  offer 3  Ready Write badge docs  sase_badges.md → FIX
  not offered  2 blocked · 1 scheduled later · 1 hidden
```

The existing dry-run hint (`-p 1,2 · -p all`) appends
`· -x N done · -X N[=why] cancel` when an unresolved offer supports a
verdict; the real-run "not pulled in" line keeps working. A pick prints
`linked Ready → Next Write badge docs  sase_badges.md ^write-badge-docs → FIX (next up) · keeps sase_badges moving · added ^write-badge-docs`.

**Bob Mac Capture Pull-In card:**

```text
 ⏭ Keep moving                                                (capsule)
 Draft the badge spec was the last sase_badges task planned today · ready tasks, not dependents
 ⏭ Keep ‹sase_badges› moving
   ☐ 1  Ship the badge renderer          Pending   → FIX
   ☐ 2  Wire badges into the README      Next      → FIX
   ☐ 3  Write badge docs                 Ready     → FIX
   2 blocked · 1 scheduled later · 1 hidden
```

Preview cards (`!` / `x`) get the same section with the hint
`↩ choose what to pull in`. Block-diff lines with
`reason == "keep_moving"` get a trailing `forward.end.fill` badge with
`.help("Keeps ‹N› moving")`.

**Kill switch**

`plan.keep_moving: true` in `~/.config/bob/config.yml` controls only
this group. Rust and the cycler both read it. `false` disables the
trigger. An invalid value falls back to `true` through the same warning
paths as `link_unblocked`. `plan.link_unblocked: false` already turns
off all offering, including this group. See §12.8.

**Walk, undo, and plan budget**

- **Walk.** The picker holds the review-walk gesture lock. After it
  settles, Esc included, the walk advances exactly once, and a pick
  composes into the single walk toast line.
- **Undo.** A same-day Obsidian reopen of a predecessor takes back its
  untouched keep-moving links and restores the picked rows' lines from
  the receipt. Alt+N releases one pick. Rust has no reopen take-back.
- **Plan budget.** The plan meter warns and never refuses.

**Gates and performance**

Order the checks from cheapest to most expensive, in both engines:

1. **G1, no I/O.** Some c ∈ C has a block ID, is not a `^prj`, and lives
   in a note whose held staged text has project frontmatter and is
   non-terminal.
2. **G2, no I/O.** N's staged text has at least one candidate: open `' '`,
   `'*'`, or `'/'`, not `#hide`, not future-scheduled, and neither R nor
   in C.
3. **G3, byte check on the day text.** The day text contains
   `#^<c.block_id>`. Capture already holds the day text. The cycler reads
   the daily note only now, and only for project-note closes.
4. **G4.** LEAF(N), using frontmatter reads of N's ancestors only.
5. **G5.** K3 and K4 on the `DayView` / live-link parse. This is the first
   step that may need the `NoteIndex`.

Budgets:

- Closes outside project notes, and closes whose task is not linked
  today, add zero I/O. The cycler's zero-read wiring test must keep
  passing.
- A triggering `!` on apollo, built in release mode against a **temporary
  copy** of `~/bob`, stays within §12.7's ≤ 70 ms target.

**Interplay with accepted decisions**

- **`decisions:unblocked-tasks-are-offered`.** This change extends that
  decision: nothing is auto-linked or preselected, there is one picker
  per gesture, and there is no cap. See
  [Unblocked Tasks Are Offered](develop/decisions.md#unblocked-tasks-are-offered).
- **`decisions:task-lanes-are-sticky`.** A pick raises the task to Next
  like any link.
- **`decisions:today-is-read-from-the-ledger`.** Planned work is read
  from live links at gesture time and never stored.
- **`decisions:mac-capture-is-a-thin-client`.** bob computes and writes;
  the Mac presents.
- **`decisions:bob-cli-releases-ride-a-daily-train`.** No phase edits
  `Cargo.toml`'s version or `CHANGELOG.md`.

- **Ledger forecast.** The [Keep-moving marks](keep-moving-marks.md) `⏭ N`
  after a Task Link equals the rows this group will offer.

### 12.16 KM — keep-moving vectors

All rows use leaf N = `sase_badges.md` (→ `sase` → `dev`). Its `^prj` R
is open and unblocked. Its predecessor T has a live link in FIX.
Select-all is the default selection unless a row says otherwise.

| # | Situation | Outcome |
| --- | --- | --- |
| KM1 | N has Ready A, Next B, Pending P; close T with `!N:t` | `keep_moving` group for N: P, B, A (lane order); `trigger: last_planned`; `unblocked_by: [T]`; slot after T's bullet; nothing written without `-p`; pick A → `[*]`, minted ID, `[fresh:: today]`, linked after T's bullet |
| KM2 | N's U (open) is also live-linked today | nothing |
| KM3 | U's live link targets a task already Done | group (closed targets do not count) |
| KM4 | U's link is struck, or sits under a closed Pomodoro | group |
| KM5 | R itself is live-linked today | nothing |
| KM6 | N is top-level, `root: true`, or orphan (LP2/3/6) | nothing |
| KM7 | N is a middle project with child K (LP9); K's tasks are Ready | group lists N's residents only |
| KM8 | T has no live link (not planned today), even though no N work is planned | nothing |
| KM9 | T's link sits under a planned `()` placeholder | group; destination is that placeholder |
| KM10 | `x` closes FIX completing T; U in FIX is incomplete and carried | nothing |
| KM11 | `x` closes FIX completing T only | group at the §12.3 closing anchor (continuation, same-name entry, or created placeholder) |
| KM12 | the same close drops U with `x~K` | nothing (the drop wins; pre-gesture baseline) |
| KM13 | every remaining resident is Blocked, hidden, or future-dated | no group, no picker, silence |
| KM14 | T was N's last open task | `project_finished` pull-in only (§12.10); no group |
| KM15 | A is also a direct dependent of T | one row, in `hand_off` |
| KM16 | R has an open prerequisite, a future date, or `#prj_is_blocked` | nothing |
| KM17 | resident `[?]` / Ready with an open prerequisite / `scheduled` tomorrow / `#hide` | folded as `blocked` / `blocked` / `scheduled` / `hidden`; `scheduled` today is offered |
| KM18 | `#ref` resident, nested subtask, recurring task due today | offered |
| KM19 | `plan.keep_moving: false`, or `plan.link_unblocked: false` | no group; other groups follow their own switch |
| KM20 | any cancel, reopen, `x*` park, raw checkbox click, or reconcile | no keep-moving offers; `x*` may offer relation rows (§12.18) |
| KM21 | draft `!N:t` then `@route:a` (links A) | the net pass drops N's group; a later item completing B drops only B's row |
| KM22 | one `x` drains two leaf projects | two groups, ordered by anchor then path |
| KM23 | T carries `[root:: sase]` | still triggers (leafness is by note) |
| KM24 | picked A became Blocked or linked before apply (cycler re-plan) | A refused per row; others apply |
| KM25 | Esc / `-p none` | nothing written, no IDs minted, no notice |
| KM26 | Obsidian: T closed with Ctrl+Enter in its own note, or Alt+] into Done | group |
| KM27 | walk-landing Ctrl+Enter | picker holds the gesture lock; the walk advances once after it settles |
| KM28 | same-day Obsidian reopen of T after picking A | A's untouched link is taken back, and A's line is restored |
| KM29 | T is R | nothing (the project closed) |
| KM30 | only keep-moving offers, plus `--require-pull-in-choice` without `-p` | write-free refusal `pull_in_choice_required` listing them |
| KM31 | a candidate carries `[dependsOn::]` and the dependents snapshot is unavailable | that candidate is folded `blocked`; the others are offered |
| KM32 | close of a task outside any project note | zero added reads (wiring test) |
| KM33 | N is `job_email_recruiters.md` → `job_2026` project → `job` area (LP13), with four Next residents | a four-row `keep_moving` group exactly as in KM1 |

Implementations copy the rows they implement into tests, citing the
vector id in a comment. If an implementation disagrees with a vector,
fix this section first in the same change.

### 12.17 LP — leaf vectors

Both engines compute leafness with the R2 walk
([pomodoro-homes.md R2](pomodoro-homes.md#r2-root-parent)); Rust uses
`HomeResolver::resolve_note`.

| # | Note | Leaf? |
| --- | --- | --- |
| LP1 | `sase_goals.md` (project → `sase` project → `dev` area) | leaf |
| LP2 | `sase.md` (project → `dev` area) | no (top-level) |
| LP3 | `sase_blog.md` (project, `root: true`, → `sase`) | no (root project) |
| LP4 | `sase_pre_blog.md` (project → `sase_blog`) | leaf |
| LP5 | `p.md` (project → sub-area `gtd_daily`) | no |
| LP6 | orphan project `o.md` (no `parent`) | no (outermost project) |
| LP7 | project whose `parent` is unresolved or ambiguous | no (the walk stops; it is outermost) |
| LP8 | project `k.md` → untyped wrapper note → `sase` | leaf (wrappers are walked through) |
| LP9 | `m.md` (project → `sase`) that has its own child project | leaf ("leaf" is the reporting role) |
| LP10 | task in `sase_goals.md` with `[root:: sase_blog]` | its note is still a leaf |
| LP11 | area, daily note, inbox file, `done/` archive, terminal project | never a leaf |
| LP12 | `parent` cycle `a ↔ b`, neither with `root: true` | leaf (matches `resolve_note`) |
| LP13 | `job_email_recruiters.md` (project → `job_2026` project → `job` area) | leaf (corrected parent) |
| LP14 | `root: true` project, no marker | no (root project) |
| LP15 | root project whose marker lists only `~~[[x]]~~ ✅` / `~~[[y]]~~ ❌` children | no (root project) |
| LP16 | LP1 plus a file `_generated/tag_pages/topic/sase.md` | leaf (excluded directories never make a stem ambiguous) |
| LP17 | root project whose only `Sub-projects` text is prose, fenced, or another task's child | no (root project; markers never change leafness) |

### 12.18 Relation successors (starts after)

A **successor label** is configured in `relations.successor_labels`.
For the example label `starts after`, an edge from S to T is a standing
offer of S when T is parked or done. It does not block S, mutate S, or
fire when the edge is authored. Offers join the gesture's picker and
are never linked automatically. The inverse shown on the target's
LINKED FROM chip is `starts before`; that spelling is inert.

```yaml
relations:
  successor_labels:
    - starts after
```

The list uses the same `relation_label_key` matching as cancel and
complete labels. A key in multiple effect lists has no effect and is
dropped from all of them. `plan.link_unblocked: false` or an empty
successor-label list disables relation offers and their source scan.
Hiding a label only removes it from suggestions. It stays configured.

#### Events

An event `(T, parked)` or `(T, done)` exists only for the gesture that
caused it; no offer state is stored. **Parked** means an explicit
hand-off gesture leaves T `[/]` Pending with no live Task Link in
today's open Pomodoros, and T had a live link on the pre-gesture
baseline. **Done** means a managed Done gesture completed T. The
baseline is today's day text after any explicit link step in the same
capture item and before the gesture strikes, moves, or drops links.

| Gesture on T | Event | Surface |
| --- | --- | --- |
| Capture close with effective parked outcome (`x*`, `x*N`, `x1*`, `x*!M`, `=x*…`); includes T already `[/]` | `parked`, only if no post-close live link remains | capture |
| Every managed Done in §12.1, including capture close, complete label, Ctrl+Enter, Alt+] into Done, and walk PRE/POST completion | `done` | capture or cycler |
| Capture `@route+id!` unlinking a `[/]` T | `parked` | capture |
| Obsidian Ctrl+Shift+Enter unlink of a `[/]` T, once the Unlink task prompt settles | `parked` | Obsidian, v1.1 |

Nothing else fires. In particular, a park that leaves another live link,
cancel, `x~` drop, plain `x` carry or defer, Alt+N, reopen, raw
checkbox, reconcile, hook, hand edit, vault sync, and relation edits do
not produce an event. A label added after T was released does not replay
the event; authoring reports `relation_successor_already_released`.
Adding a link to a parked T before a later item completes the batch
drops that T's parked event.

#### Rule

```text
E(g)        = {(T, done) : T ∈ C(g)}
            ∪ {(T, parked) : T had a live Task Link on BASELINE,
                             T is [/] after g, and T has no live link on the post-g day}
EDGES(T)    = accepted LINKS entries on S resolving to T, with S ≠ T
              and relation_label_key(label) ∈ successor_labels
              — staged LINKS text overlays disk; LINKED FROM is never read
RELEASED(X) ⇔ X is Done or Cancelled
              ∨ (X is [/] with no live link on the post-gesture day)
```

For each source S reached by an event target, apply the first matching
rule:

| Rule | Check | Result |
| --- | --- | --- |
| R1 | S is not an open `#task`, lives under `done/`, or is in the previous daily note | Skip, unreported |
| R2 | S was parked by this gesture or was live-linked on BASELINE | Held `already_planned` (JSON only) |
| R3 | S is `[/]` | Held `already_started` |
| R4 | S is `[?]`, has an own open prerequisite, is scheduled after today, or is project-blocked after this gesture's recoveries | Held `blocked` with `waits_on`, `scheduled`, or `project` |
| R5 | S has whole-token `#hide` | Held `hidden` |
| R5a | S has the `#agent` tag, or a linked agent that is not over: its run is still going, or a change request waits for its redo | Held `has_agent`. When S is tagged and an [agent wait label](task-relations.md#24-agent-wait-labels) is on one of its links, `starts_after` names the task that holds it: an event target that is still open, else another open one, else the event target |
| R6 | Another successor-label target T′ of S resolves and is not RELEASED | Held `waits_for` with the waiting targets; unresolved targets are ignored, and every event target counts as released |
| R7 | S is `[ ]` Ready or `[*]` Next | Offer S in `relation` |

When `[dependsOn::]` exists but the dependents snapshot is unavailable,
S is held `blocked` (parity with KM31). The relation engine reads
accepted source LINKS, resolves them by the reconcile target rules, and
never reads generated mirrors.

#### Groups, deduplication, and order

There is one group for each `(T, label key)` with at least one offered
row. A group has `group: "relation"`, `trigger: "relation"`, the event
target T, the configured label, and event `parked` or `done`. If S is
reached from multiple event targets in one gesture, it appears once,
under the first group in event order, with suffix `after “T1” and
“T2”` or `after “T1” and k more`.

Deduplication is by task identity; the surviving row keeps every
offered reason. Group priority is `hand_off > relation > project >
project_finished > keep_moving`. A direct dependent of a completed T
stays in `hand_off` and carries relation as a second reason. Parking T
instead leaves that dependent blocked. An S also offered as a project
resident, project-finished pull-in, or keep-moving row moves to its
relation group when R7 offers it, while retaining every recovery those
rules perform. If the relation is held by R1–R6 (R5a included) but another group can
offer S, that other offer remains selectable and the relation hold is
reported separately. A project group with no selectable rows keeps
its existing empty-group behavior.

Groups follow that priority, then anchor ledger order, note path, and
line. Relation groups sort by T's anchor position, then T's note path
and line. Rows inside a relation group sort Next before Ready, then
note path and line. Numbering, keys, and selection are the existing
§12.2 rules.

#### Placement and pick

Placement uses the triggering target's §12.3 anchor and D7 type
routing. A `done` event uses the struck-bullet slot, closing anchor,
`inherit`, or implicit destination. A `parked` `x*` event uses the
closing continuation (the matching open same-name entry, else a new
placeholder). A capture `@route+id!` unlink uses T's first removed-link
slot, or the implicit destination if cleanup removed that entry. Obsidian
unlink placement ships in v1.1. A placeholder is never created only to
display an offer.

A picked row follows the ordinary successor write: Ready or Blocked
becomes Next as allowed by the event rule; Next stays Next. Bob mints a
missing block ID, stamps `[fresh:: today]` (clearing `[unblocked::]`
and `[keeps::]`), and inserts a plain Task Link. A Pending source is
held and is never offered. Unpicked rows write nothing: no status,
mint, freshness, recovery, `[unblocked::]`, tickler, or link. Skipping
S at a park is stateless; it can be offered again when T is done.

Obsidian replans with picks against fresh text. If the edge vanished,
S is no longer eligible, or T's event no longer holds, that row is
refused; no substitute is selected. Capture plans the pick in its
single batch pass.

#### Batch and uncertainty

In a multi-item capture draft, a successor edge added by an earlier
item is visible in staged text (SA19). An edge added after its target
was parked does not fire retroactively and warns
`relation_successor_already_released` (SA20). A later item linking,
completing, cancelling, dropping, starting, or re-blocking S removes
its row. A later item live-linking a parked T drops that T's parked
group (SA21).

If the Rust relation-source snapshot is incomplete, or Obsidian's
`api.relationIndex` is absent or not ready, the gesture succeeds with no
relation rows, `relation_check: "unavailable"`, and a muted uncertainty
line. If the gate is off, no scan runs and no relation fields are
emitted. Rust builds one batch-scoped fresh source snapshot from the
shared path set, byte-prefilters `**LINKS` and the event target's block
IDs, then overlays staged files. An unreadable `LINKS` note still makes
the snapshot incomplete even when it lacks those block IDs. It never uses a persistent cache or
the 60-second relation-label cache. Obsidian reads
`api.relationIndex.incoming(path, blockId)` and re-reads candidate S.

#### Copy and presentation

`‹T›`, `‹S›`, and `‹T′›` are cleaned task text truncated to 48
characters with `…`. `‹label›` uses the configured spelling; `‹Label›`
capitalizes its first letter. Relation groups use 🪢 (Obsidian
`link-2`, Mac `link`), neutral accent, and lane names. They never use
🔓 or "unblocked". Every relation surface says which relation fired,
what happened to T, and that these are the user's links, not
dependents.

| Element | Copy |
| --- | --- |
| Group title | `‹Label› “‹T›”` |
| Why, parked | `“‹T›” is parked · Pending, off today's plan` |
| Why, done | `“‹T›” is done` |
| Contrast tag | `your links · not dependents` |
| Fold line | `not offered · “‹S›” waits for “‹T′›” · 1 already started · “‹S′›” has an agent · 1 blocked · 1 hidden` (omit zero parts; several waits add `+N more waiting`; several agents read `2 have agents`) |
| Row suffix, several triggers | `after “‹T1›” and “‹T2›”` / `after “‹T1›” and k more` |
| Second reason | `· ‹label› “‹T›”` |
| Picker/card title, relation-only | `‹Label› “‹T›”` / `‹Label› k tasks`; mixed pickers keep the existing title |
| Mac capsule | `‹Label›` |
| One picked notice | `🪢 Next in ‹DEST›: ‹S› · ‹label› “‹T›”` |
| Several picked notice | `🪢 n linked → ‹DEST› · ‹label› “‹T›”` |
| Mixed with dependency rows | Existing 🔓 forms; relation picks count as linked |
| Held notice | `🪢 “‹S›” ‹label› “‹T›” · not offered: waits for “‹T′›”` / `already started` / `blocked (waits on n)` / `scheduled ‹Mon D›` / `blocked by its project` / `hidden` |
| Held notice, `has_agent` | `🪢 “‹S›” has an agent · it starts when “‹T›” lands` / `🪢 “‹S›” already has an agent`. The titles leave out tags and agent links |
| Uncertainty | `🪢 Couldn't check ‹label› links · nothing offered` (several labels: `relation links`) |
| CLI header | `‹Label› “‹T›” · it is parked (your 🪢 links, not dependents)` / `· it is done (…)` |
| CLI held row | `not offered  “‹S›” waits for “‹T′›” · 1 already started` |
| CLI linked suffix | `· ‹label› “‹T›”` |
| Mac notification | `🪢 Pulled in n · ‹label› “‹T›”` |
| Mac block-diff badge | SF `link`, `.help("Offered by your relation link")` |

Already-planned held rows are JSON-only; silence when a gesture has no
selectable offer and no other notice. Capture's `--dry-run` adds these
rows without changing the existing close rows:

```text
would close BUILD 1145-1220 (35m)
  Next → Pending  Send implementation prompt  agents.md ^implement · Parked · not carried
  Starts after “Send implementation prompt” · it is parked (your 🪢 links, not dependents)
  offer 1  Ready  Prepare evaluation prompt  agents.md ^evaluate → BUILD
  not offered  “Write rollout notes” waits for “Ship schema change”
  -p 1 · -p all
```

The Mac card renders bob-authored group copy:

```text
 🔗 Starts after                                                       (capsule)
 🔗 Starts after “Send implementation prompt”          your links · not dependents
    “Send implementation prompt” is parked · Pending, off today's plan
    ☐ 1  Prepare evaluation prompt                         Ready   → BUILD
    not offered · “Write rollout notes” waits for “Ship schema change”
  ⇧↩ none                                                       ↩ pull in 1
```

The Obsidian picker uses a neutral relation group in a mixed Done picker:

```text
┌──────────────────────────────────────────────────────────────────────┐
│ ⑂  Pull in successors of Send implementation prompt                   │
│ [ Filter tasks, notes, and groups                                  ]  │
│   Hand-offs                                                           │
│   □ Ship the schema change            sase · Ready · → BUILD          │
│ │ 🔗 Starts after “Send implementation prompt”  your links · not dependents │
│ │ “Send implementation prompt” is done                                │
│ │ □ Prepare evaluation prompt          agents · Next · → BUILD        │
│ │   not offered · 1 already started                                   │
│  Tab toggle and move · ↵ pull in · Esc none                           │
└──────────────────────────────────────────────────────────────────────┘
```

The mixed picker keeps its existing title and
`git-pull-request` header icon. A relation-only picker uses the relation
title and `link-2` icon. Nav and notice API v3 details are in §12.13.

### 12.19 SA — relation successor vectors

These vectors extend the `hand_off`, `project`, `project_finished`, and
`keep_moving` offer rules. Bob-cli owns
`tests/fixtures/relation_successor/vectors.json`; bob-plugins copies it
byte-for-byte. The contract fixture has `config`, `key`, `rule`, and
`copy` sections. Rule cases use a shared base fixture (Ready source S
in `agents.md`, `starts after` T, T Next and linked in today's open
`BUILD`) plus explicit case overrides. Expected groups include event,
label, `after` target, and ordered row keys/lane/suffix; expected held
rows include key and reason. Vectors marked UI-only are covered by the
surface that owns them, not the pure rule engines.

| # | Situation | Outcome |
| --- | --- | --- |
| SA1 | `x*` parks T; T has no other live link | `relation` group `Starts after “Send implementation prompt”`, event `parked`, S offered at closing anchor; no write without `-p`; pick → `[*]`, `[fresh:: today]`, link in continuation |
| SA2 | Same, but T is linked in a later open placeholder | Silence |
| SA3 | Same, with T already `[/]` before the park | Offered; the park is the event |
| SA4 | `!agents:implement` | Event `done`; slot right after T's struck bullet |
| SA5 | `x` with T embedded, or `x!1` completing T | Event `done`; closing anchor |
| SA6 | Cancel T; `x~` drop; Alt+N release; plain `x` carry/defer; raw checkbox; reconcile | Silence |
| SA7 | S is `[/]` | Held `already_started`; muted held notice; no picker |
| SA8 | S is `[?]`, has an own open prerequisite, is scheduled tomorrow, or is project-blocked | Held `blocked` with `waits_on`, `waits_on`, `scheduled`, or `project` |
| SA9 | S has `#hide` | Held `hidden` |
| SA10 | S is already live-linked today | Held `already_planned`, JSON only |
| SA11 | S also starts after T2 (Ready, unplanned) | Held `waits_for [T2]`; later parking T2 offers S under T2's group |
| SA12 | One `x*` parks T and T2; S starts after both | One row under the earlier target group, suffixed `after “…” and “…”` |
| SA13 | S's other target does not resolve | Ignore unresolved target; offer S |
| SA14 | S also depends on T; T done | One `hand_off` row with relation as second reason; parking T leaves S held `blocked` |
| SA15 | S is a resident of a project whose `^prj` T's Done recovered | One row in relation group; S is still recovered |
| SA16 | Skip S at park, then complete T later | Offer S again |
| SA17 | Pick S at park, then T done later | Held `already_planned` silently |
| SA18 | `x*!2` completes A (with dependents) and parks T | One picker: Hand-offs, then `Starts after “T”` |
| SA19 | Draft adds `starts after` edge, then `x*` | Offer S through staged edge |
| SA20 | Draft `x*`, then adds the edge | No offer; warn `relation_successor_already_released` |
| SA21 | Draft `x*` offers S, then links S or re-links T | Drop S's row or T's parked group |
| SA22 | Label typed `Starts  After:`; `starts before` stored on T's LINKS | Key matches; `starts before` is inert; authoring shows inverse hint (key/authoring) |
| SA23 | Key is in both `successor_labels` and `complete_labels` | No effect from either list; one warning (config) |
| SA24 | `successor_labels: []` or `plan.link_unblocked: false` | No relation field and no scan (config/performance) |
| SA25 | Edge added in Obsidian 5 seconds before `x*` | Found by fresh lookup, without TTL (UI/wiring) |
| SA26 | Neither task has `[id::]`; `relations.linked_from_lines: false` | Still found; no dependency fields written |
| SA27 | Rust source snapshot incomplete / JS relation index not ready | No rows; `relation_check: unavailable`; muted line; gesture succeeds (UI) |
| SA28 | S is closed, under `done/`, or in previous daily note | Skip, unreported |
| SA29 | Picked S lost its edge, became Blocked, or linked before Obsidian apply | Refuse that row; nothing substituted (UI revalidation) |
| SA30 | Author edge to already parked / closed T | Caveat `already parked — … offered when it is done` / `already closed — nothing left to wait for`; no offer at commit (authoring) |
| SA31 | `@agents+implement!` unlinks a `[/]` T | Event `parked`; offer at T's former slot |
| SA32 | `@agents+implement!` unlinks a `[*]` T | Silence |
| SA33 | Obsidian unlink prompt settles on `[/]` T | Relation picker with event `parked`; canceling the prompt is silent (v1.1 UI) |
| SA34 | Nav `api.successors.version < 3` | Cycler plans no relation group; close succeeds (UI gate) |
| SA35 | Same-day Obsidian reopen of T after picking S | Take back S's untouched link (UI undo) |
| SA36 | Plain `x` parks/completes nothing, or JS closes T with no incoming successor-label edge | Zero added reads (performance/wiring) |
| SA37 | S has `#agent` | Held `has_agent`: `“S” has an agent · it starts when “T” lands` when the label holds agents, else `“S” already has an agent` |
| SA38 | S has `#agent`, T is done, and S also waits for T2 | `starts_after` is T2 while T2 is open, else T |
| SA39 | S links an agent that is not over, with or without the tag | Held `has_agent`, without `starts_after` when S has no tag |
| SA40 | The linked agent is over: in Review, accepted, failed, or replaced by a later run | Offer S |
| SA41 | S is tagged and also `[/]`, Blocked, or `#hide` | Held for that reason, not `has_agent` |

### 12.20 Note pull offers

A complete, lone `@route` capture item is an explicit request to inspect the
vault-root file `<route>.md` and offer its eligible tasks through the existing
Pull-In protocol. It has **no predecessor**: a note pull is not a completion
or recovery event, and its rows ride the successor-offer protocol only for
numbering, keys, selection, and atomic writes. It does not use a new picker.

#### Trigger and eligible residents

The item must be exactly one task-list header line with no section, task text,
bullets, or other markers. `@route` plus bullets remains a task list;
`@route#section` alone remains `empty_list`. Routes resolve like task capture
to a root `<route>.md`, lower-cased, with no alias lookup. The note may already
be on disk or have been staged by an earlier item; otherwise capture refuses
`pull_note_missing`.

Classify every `#task` checkbox line in the source note, including nested
subtasks, in this first-match order:

| Resident | Result |
| --- | --- |
| The source note's own `^prj` task | Never offered or counted; it represents the project's lifecycle |
| Done, Cancelled, custom, or unknown status | Ignored and uncounted |
| `[?]`, an own open prerequisite, or `#prj_is_blocked` | Folded as `blocked` |
| `scheduled` after today | Folded as `scheduled` |
| Whole-token `#hide` | Folded as `hidden` |
| A live Task Link in today's open Pomodoros (§12 Live link) | Folded as `already_planned` |
| `[/]` Pending, `[*]` Next, or `[ ]` Ready | Offered |

An own open prerequisite is proved only when the candidate has a non-empty
`[dependsOn::]`. Build the vault-wide dependents snapshot only for those
candidates. If that snapshot is unavailable, fold the candidate as `blocked`;
Bob never offers a task it cannot prove unblocked. A blocked source project's
reason comes from its `^prj` task and is retained in empty-pull copy.

`#ref` tasks, nested subtasks, and recurring tasks whose occurrence is today
or earlier are eligible. A `scheduled` date of today is eligible. The source
note's `^prj` never appears in counts, and sub-project residents are not
included. Inbox files are valid sources. Each offered inbox row has
`inbox: true`; a picked Ready task becomes Next and is passed to the existing
batch inbox-route detector, while picked Pending and Next tasks do not become
route candidates.

#### Order, keys, and destinations

Rows sort Pending → Next → Ready, then by line in the source note. Note-pull
groups sort after all other offer groups, then in capture-draft item order.
Offer numbering continues across the whole draft. Each group has one row per
key: the earliest note-pull item that offers that key owns it, and a later
note pull omits the duplicate. A later item that completes, blocks, links, or
explicitly drops an offered task removes that row in the final net pass.
Rows a later item moves follow the move and keep their offer key and source:
`note_path`, `block_id`, and the link name the task's final home, while
`offer.note` still names the requested `@route` note, so the row stays in that
note's group with that note's fold counts.

Keys are computed from the source note staged **before any pick**. A task with
a block ID uses `<note_path>#^<block-id>`; otherwise it uses the stable
note-path and description digest key from §12.2 KEYS, including its `~k`
duplicate suffix. This keeps preview keys valid when a later selection is
submitted.

There is no predecessor anchor. Placement is the normal typed placement used
for a capture link or `project_created` row:

- an open Pomodoro with the task's effective type is `typed`;
- when none exists, a new `— TYPE` placeholder is `created`;
- without an effective type, use the current or next open entry as
  `implicit`, with `fallback: true`.

Placement is planned in offer order. Once the first picked or previewed DOCS
row would create the DOCS session, a later DOCS row shows `typed`. A new
placeholder is written only if a picked task lands there. Because the preview
needs destinations, note pull reads today's daily note and returns the usual
missing-file or no-eligible-Pomodoro error when placement cannot be resolved.

#### Picks and writes

A pick writes the same core fields as a picked `keep_moving` or `hand_off`
row (§12.4): `' '` becomes `'*'`, while `'*'` and `'/'` stay unchanged; a
missing block ID is minted; `[fresh:: today]` is stamped, clearing
`[unblocked::]`; and a plain Task Link is inserted at the destination. Only a
pick that changes `' '` to `'*'` clears `[keeps::]`; a `'*'` or `'/'` pick
[keeps its count](freshness.md#today-links). Schedules, `[id::]`, and
`[dependsOn::]` are untouched. Do not call `plan_task_link`, which retires
schedules. A task created by an earlier item of the same draft is stamped the
same way.

Unpicked rows write nothing: no status change, ID mint, Task Link,
`[unblocked::]`, or recovery. JSON reports `not_linked: "not_selected"`.
There is no keep-moving-style group invalidation because a note pull is a
request, not a trigger. An earlier item that links a resident makes it
`already_planned`; an earlier item that creates a task in the source note can
make that task offerable, with the created-task freshness exception above.
Any batch failure rolls the entire draft back.

#### Selection and refusals

`-p, --pull-in` accepts numbered offers or keys, `all`, and `none` as defined
by §12.14:

| Input | Result |
| --- | --- |
| No `-p`, or `-p none` | Success with no write; rows are `not_selected`; human output says `nothing pulled in · choose with -p …`, and dry runs append the verdict hint when an unresolved offer supports Done or Cancel |
| `-p 1,3`, `-p sase.md#^ship-renderer`, or `-p all` | Existing Pull-In selection; stale, unknown, or out-of-range picks give the existing teaching error and write nothing |
| `--require-pull-in-choice`, no `-p`, and at least one offer | Existing write-free `pull_in_choice_required` refusal with `pull_in` and flat `offers` |
| No offered task, with any `-p` value | `nothing_to_pull_in`, with folded counts; no write |
| Source note is neither on disk nor staged | `pull_note_missing`; no write |
| No daily note or no eligible Pomodoro | Usual missing-file or no-eligible-Pomodoro error; no write |

The empty-pull JSON is additive:

```json
{
  "ok": false,
  "code": "nothing_to_pull_in",
  "note_pull": {
    "note": "sase.md",
    "route": "sase",
    "folded": {"already_planned": 2, "blocked": 3, "scheduled": 1,
                "hidden": 1, "sub_projects": 0,
                "already_started": 0, "waits_for": 0}
  }
}
```

Fold copy omits zero counts, in this order: `already planned`, `blocked`,
`scheduled later`, `hidden`. When no open residents exist, say `it has no open
tasks`. When the source is a blocked project and has no offers, name its
project reason, for example `the project is blocked (its ^prj waits on 1
task)` or `is scheduled for 2026-11-20`.

| Empty-pull case | Message |
| --- | --- |
| Some residents folded | `nothing to pull in from sase.md: 2 already planned · 3 blocked · 1 hidden` |
| No open residents | `nothing to pull in from sase.md: it has no open tasks` |
| Blocked project | `nothing to pull in from sase_badges.md: the project is blocked (its ^prj waits on 1 task)` or `is scheduled for 2026-11-20` |

The `pull_note_missing` message is:

```text
@foo pulls ready tasks from foo.md, which does not exist: add `- <task>` bullets below it to start a list there, or run 'bob capture-targets' to list routable notes
```

#### Reporting and copy

Capture remains unversioned (`ok`, no `schema_version`). A successful item
uses `kind: "note_pull"` and carries:

```json
{
  "kind": "note_pull",
  "note_pull": {
    "note": "sase.md",
    "route": "sase",
    "successors": [{
      "trigger": "note_pull", "unblocked_by": [], "inbox": false,
      "offer": {"group": "note_pull", "project": null, "key": "sase.md#^task",
                "note": "sase.md"}
    }],
    "folded": {"already_planned": 2, "blocked": 3, "scheduled": 1,
                "hidden": 1, "sub_projects": 0,
                "already_started": 0, "waits_for": 0}
  },
  "pull_in": {
    "supported": true, "offer_count": 1, "choice": null, "picked_count": 0,
    "groups": [{
      "group": "note_pull", "note": "sase.md",
      "folded": {"already_planned": 2, "blocked": 3, "scheduled": 1,
                  "hidden": 1, "sub_projects": 0,
                  "already_started": 0, "waits_for": 0},
      "copy": {"title": "Pull from ‹sase›", "why": null,
               "tag": "ready in sase", "glyph": "note_pull"}
    }],
    "copy": {"title": "Pull from ‹sase›", "capsule": "Pull in",
             "glyph": "note_pull"}
  }
}
```

Rows use the exact `unblocked[]` row shape with `trigger: "note_pull"`,
`unblocked_by: []`, and `inbox`; the offer has `group: "note_pull"`,
`project: null`, and `note`. `pull_in.groups[]` adds `note` only for this
group. `offer.note` and `pull_in.groups[].note` identify the requested source
note; a row's `note_path` identifies its final resident location, which differs
only when a later item in the same draft moved the task. Group membership,
headers, and fold counts follow `offer.note`; a payload without it falls back
to `note_path`. Other offer groups omit `offer.note`. The group
fold includes `already_planned`, `blocked`, `scheduled`, `hidden`,
`sub_projects`, `already_started`, and `waits_for`; zero fields may be
omitted as in other groups. Pomodoro block diffs mark picked lines with
`reason: "note_pull"`, and `TaskBlockRole` is `NotePull`. Dry-run and real-run
JSON match for the same flags apart from `dry_run` and preview wording.

| Element | Copy |
| --- | --- |
| Group title | `Pull from ‹N›` |
| Contrast tag | `ready in ‹N›` |
| Fold line, omitting zero counts | `2 already planned · 3 blocked · 1 scheduled later · 1 hidden` |
| Top title, only note-pull groups | `Pull from ‹N›` / `Pull from 2 notes`; mixed groups keep the existing title |
| Capsule | `Pull in` |
| Glyph and tint | `📥` (Mac `tray.and.arrow.down.fill`); existing Next status colour token |
| CLI group header | `Pull from N · k ready tasks` (`1 ready task`); after picks, `Pull from N · p of k pulled in` |
| CLI fold row | `not offered  2 already planned · …` |
| CLI no-pick hint | `nothing pulled in · choose with -p 1,3 or -p all`; with one offer, `-p 1`; dry runs append `· -x N done · -X N[=why] cancel` when an unresolved offer supports Done or Cancel |
| Mac footer verb | `Pull In` |
| Mac preview hint | `↩ choose what to pull in · ⇧↩ start a list` |
| Mac prompt status / VoiceOver | `Choose tasks to pull in from ‹N›`; with several distinct source groups, `Choose tasks to pull in from 2 notes` |
| Mac empty state | `Nothing ready in ‹N›` above the fold line |
| Mac notification title | `📥 Pulled in k from ‹N›`; mixed drafts use the existing summary and count note-pull picks as pulled in |
| Mac notification body | Picked task texts and destinations, e.g. `Ship the badge renderer → FIX · Write badge docs → DOCS` |

#### Gates and interaction

Non-pull drafts pay nothing; detection is lexical during parse. A pull reads
the staged source note (if present), today's daily note, and the `NoteIndex`
needed to resolve live links. Read the dependents snapshot only when a
candidate has non-empty `[dependsOn::]` (§12.20 Eligible residents). Against a
temporary copy of the largest area/project note and `mac_inbox`, a release
build's `bob capture --dry-run -f json @<route>` stays within the 70 ms target
in §12.7. Never measure against the live vault.

Note-pull groups follow the consent rule in `unblocked-tasks-are-offered`:
Bob offers every qualifying row but links only explicit picks. The source note
comes from the route and staged note text; `already_planned` is read at
runtime from live Task Links under today's open Pomodoros, never from tags or
path filters (`today-is-read-from-the-ledger`). The offer set uses sticky Pending/Next
lanes and the same freshness write as other picks (`task-lanes-are-sticky`),
while `ready-is-freshness-gated` still governs review buckets, not this open-
lane source. Bob owns route parsing, previews, placement, copy, and writes;
Mac Capture renders Bob's response and submits one capture call
(`mac-capture-is-a-thin-client`). This is a grammar and JSON contract change,
so the normal daily release train and exact-SHA CI rules apply
(`bob-cli-releases-ride-a-daily-train`). There is no configuration switch,
type filter, sub-project traversal, or Obsidian surface.

### 12.21 NP — note pull vectors

These vectors pin the note-pull offer rules and use the same pre-write key,
selection, and batch semantics as the other Pull-In groups. Fixture: area
`sase.md` (→ `dev`), a daily note with an open `FIX` Pomodoro and no `DOCS`
entry, and fixed `BOB_NOW`. Select-all applies unless a row says otherwise.

| # | Situation | Outcome |
| --- | --- | --- |
| NP1 | `@sase`; Ready A, Next B, Pending P, none linked | One `note_pull` group: P, B, A; `trigger: note_pull`; `unblocked_by: []`; nothing written; exit 0 |
| NP2 | `-p all @sase` | P and B are linked with unchanged status; A goes `[ ]`→`[*]`; missing IDs are minted; all three are stamped fresh, clearing `[unblocked::]`; only A loses its `[keeps::]`; links use typed destinations |
| NP3 | B has a live link today | B is folded `already_planned` |
| NP4 | B's link is struck, or sits under a closed Pomodoro | B is offered |
| NP5 | Residents `[?]` / Ready with open prerequisite / `#prj_is_blocked` / scheduled tomorrow / `#hide` | Folded blocked / blocked / blocked / scheduled / hidden; scheduled today is offered |
| NP6 | N is a project | `^prj` is never offered or counted |
| NP7 | N has sub-projects with Ready tasks | Only N's residents are offered |
| NP8 | Done, cancelled, or custom-status residents | Ignored and uncounted |
| NP9 | `#ref` resident, nested subtask, recurring task due today | Offered |
| NP10 | Every resident folded, or no open tasks (any `-p`) | `nothing_to_pull_in` with the fold; writes nothing |
| NP11 | N's `^prj` waits on an open task | `nothing_to_pull_in` names the project reason |
| NP12 | `@nosuch` with no `nosuch.md` | `pull_note_missing`; writes nothing |
| NP13 | `--require-pull-in-choice` without `-p` | `pull_in_choice_required` with `pull_in` and flat `offers`; writes nothing |
| NP14 | `-p 3`, `-p sase.md#^ship-renderer`, `-p 9` | Numeric pick, key pick, and teaching error listing current offers |
| NP15 | `-p none` | Success; nothing written; no IDs minted |
| NP16 | `-p 1 @mac_inbox` picks a Ready inbox task | An inbox-route candidate (`-i 1=health` moves it in the same batch); a picked Next inbox task is not a candidate |
| NP17 | Draft `Write docs @sase` then `@sase` | The new task is offered unstamped; picking it stamps it fresh |
| NP18 | Draft `@sase` then `@sase:docs` | The later link drops A's row in the final net pass |
| NP19 | Draft `!sase:t` recovers dependent D in `sase.md`, then `@sase` | D appears once in `hand_off`; the pull omits it |
| NP20 | Draft `@sase` then `@dev` | Two groups in item order; offer numbers continue |
| NP21 | A has type DOCS and no DOCS entry exists | Destination is `created`; placeholder is written only when A is picked; a second DOCS offer shows `typed` |
| NP22 | Candidate has `[dependsOn::]` and the snapshot is unavailable | Candidate is folded `blocked` |
| NP23 | No daily note or no `## Pomodoros` | Usual missing-file or no-eligible-Pomodoro error |
| NP24 | `@sase` then `- Call the bank` | A task list, unchanged |
| NP25 | `@sase#Ideas` alone | `empty_list`, unchanged |
| NP26 | `@dev` directly followed by `@cash` then `- b` | `@dev` is a note pull; `@cash` is a task list |
| NP27 | `bob capture-parse -f json -- @sase` | Mode `note_pull`, `needs: []`, list `count: 0`, `grammar: 9` |
| NP28 | Same vault and flags, dry run vs real run | Identical JSON apart from `dry_run` and preview wording |

### 12.22 Resolving offers

A successor card can stage one verdict per offer row: **Leave**, **Pull in**,
**Done**, or **Cancel**. Leave is the default and only lets ordinary recovery
stand. Pull in keeps the existing selection behavior (§12.13–§12.14). Done and
Cancel resolve that task as part of the same gesture. A row cannot be both
pulled in and resolved.

**Eligibility belongs to Bob.** Bob returns the per-row `close` descriptor
(§12.5), including its reason and scope note. Presenters render those fields;
they do not infer eligibility or consequence copy. New tasks from the same
capture, recurring tasks, muted rows (including blocked, folded, and already
planned offers), unsupported statuses, and rows whose identity cannot be
revalidated cannot be resolved. A close key addresses the pre-write offer
identity: `<path>#^<id>` when it has an ID, otherwise the stable description
digest key. A look-alike task is never substituted when that identity changes.

**Staging and commit.** Done and Cancel act on the highlighted row only,
never on the marked pull-in set. The same verdict key toggles its row back to
Leave; a different verdict replaces the current one. `Ctrl+X` stages Done;
`Ctrl+Shift+X` opens an optional inline Cancel reason, whose Return confirms
the reason (blank is allowed). Both advance to the next eligible row. The
chords use literal Control, are scoped to the successor card, and ignore key
repeat and input composition. Cmd+X remains Cut; on Linux, Ctrl+X in a
selected filter span remains Cut. Obsidian also offers hover buttons that stage
the same highlighted-row verdict. Until Apply, rows show ✓ or ⊘ and their
consequence without strikethrough.

Return applies every staged verdict with the gesture's existing write pass.
Once any verdict is staged, Return never falls back to the highlighted row.
With pending verdicts, the first Esc says `Esc again to discard {N} closes`;
the second discards them. Obsidian's
`Ctrl+Shift+Enter` destination override applies to pull-in rows only. On Mac,
`⇧↩` applies verdicts and skips pull-ins; `⌃↩` applies both and opens notes.
The footer reports nonzero counts as `pull in {P} · ✓ {D} done · ⊘ {C} cancel`;
the plan meter counts pull-ins only. The task-merge picker does not use these
chords.

**Task writes and recovery.** Done uses the existing completion writer:
root-only `[x]` plus `[completion:: today]`, with no Work Log prompt. Cancel
uses the Task Card cancel writer: root-only `[-]` plus `[cancelled:: today]`.
A nonblank reason is prepended to the Cancel Log as
`*YYYY-MM-DD HH:MM* — <reason>`, creating it when needed. A blank reason
creates no log when none exists; when a Cancel Log already exists, it prepends
the stamped `🤷 no reason given` entry. Open subtasks stay open and the
descriptor's `scope_note` reports them as `· its {N} open subtask(s) stay
open`. Completing a `^prj` also leaves its residents open and reports
`· its {N} open task(s) stay open`. Canceling a `^prj` instead reports a
separate `cancel_scope_note`: `· takes its {N} open task(s) with it`, or
`· takes its {N} open task(s) and {M} sub-project(s) with it`, where N counts
open resident tasks and M counts direct open child projects in the
`## Projects` catalog. The lifecycle settle cancels that work after the gesture commits;
external dependents still use ordinary recovery. Neither outcome stamps
freshness or changes the keep count.

Dependents recover through the ordinary recovery rules, including the
`[unblocked:: today]` WRITE stamp when applicable. For a project Cancel,
residents are left to the project cascade and are not individually recovered;
open dependents outside the project still recover. Card-resolved rows do not
produce a second offer round in v1. Recovered dependents are included in the
receipt and marked `not_linked: "resolved_in_card"`; they return through the
existing review rules, normally as tomorrow's TICKLER. A `project_finished`
offer may resolve its existing `^prj` task as Done in the same gesture that
completes the project's last task.

**Canonical consequence and receipt copy** is authored by Bob and shared by
all presenters. `{S}` is the resolved task text, `{D}` a dependent's text,
`{P}` a `^prj` row's project note stem, `{Status}` the row's status name as
the card shows it, and counts use singular/plural forms. Notation follows the
parent verdict contract verbatim:

| Where | Text |
| --- | --- |
| Consequence, Done | `✓ Completes “{S}” · {Status} → Done` |
| Consequence, Done on a `^prj` | `✓ Finishes ‹{P}› · {Status} → Done` |
| Consequence, Cancel | `⊘ Cancels “{S}” · {Status} → Cancelled` |
| Unblock suffix | `· unblocks “{D}”` / `· unblocks {k} tasks` |
| Tickler suffix (every recovered dependent stamped) | `· back tomorrow as a tickler` / `· back tomorrow as ticklers` |
| Scope suffix | `· its {N} open subtask stays open` / `· its {N} open subtasks stay open`; Done on `^prj`: `· its {N} open tasks stay open`; Cancel on `^prj`: `· takes its {N} open task(s) with it` or `· takes its {N} open task(s) and {M} sub-project(s) with it` |
| `why` (new) | `“{S}” is new in this capture — drop it from the draft instead` |
| `why` (recurring) | `“{S}” repeats — close it with `!` so Bob writes the next occurrence` |
| `why` (status) | `“{S}” is {Status} — only open tasks close here` |
| `why` (old nav; Obsidian only) | `Update Bob Navigation Hotkeys to close tasks from this card` |
| `why` (muted) | `“{S}” is muted — only selectable offers close here` |
| `why` (changed identity) | `Changed since the card opened — reopen to see the current row` |
| Receipt, Done | `✓ completed “{S}” · {Status} → Done`, plus `· unblocked “{D}”` / `· unblocked {k} tasks`; a dry run uses `✓ would complete …` / `would unblock` |
| Receipt, Cancel | `⊘ cancelled “{S}” · {Status} → Cancelled · “{reason}”` (no reason clause when blank), plus the unblocked clause; a dry run uses `⊘ would cancel …` |
| Receipt, tickler line | `↳ “{D}” back tomorrow as a tickler` / `↳ {k} unblocked tasks back tomorrow as ticklers` |
| Receipt, Obsidian refusal | `{n} not closed · changed since the card opened` |
| Status line, Esc armed | `Esc again to discard {N} close` / `Esc again to discard {N} closes` |
| Footer summary | `pull in {a} · ✓ {b} done · ⊘ {c} cancel`, omitting zero segments; the plan meter counts pull-ins only |
| Reason field | placeholder `Why cancel? (optional)`, trailing hint `↵ · Esc back` |
| Cancel row detail | `“{reason}”`, or `no reason` (faint) |
| Accessible state | `will be completed` / `will be cancelled: {reason}` / `will be cancelled, no reason` |

The consequence copy assumes only that row closes; the receipt reports the
exact joint result. Machine refusal codes (`new_task`, `recurring`, `muted`,
`status`, `changed_identity`) stay in `OfferCloseRefusal`; `why` is display
copy and is never parsed to infer a refusal. ✓ uses the existing Done green
and ⊘ the existing Cancelled tint; amber is for caveats and red for errors,
following relation complete/cancel. A task is never struck through before its
write. Obsidian's post-write Undo is all-or-nothing and guarded: it restores
exact preimages only while every touched file still equals what the verdict
step wrote, says why when it refuses, and restores only verdict and recovery
writes while leaving earlier picks and predecessor closes intact. It never
captures unrelated concurrent edits into an Undo preimage. Reopening the
predecessor does not reopen resolved rows.

**Write failures differ by surface.** Capture is all-or-nothing: if a verdict
target is stale, the batch writes nothing and the card can reopen with its
staged choices. Obsidian remains best-effort: a changed row is refused alone,
other valid rows may apply, and the predecessor close is not rolled back.
Both bind the verdict to the preimage shown in the card. Obsidian treats Bob's
ordinary recovery of the row as the same preimage: a Blocked `[?]` to Ready
`[ ]` flip, an added (or restamped) `[unblocked:: <date>]` field, a removed
`#prj_is_blocked` tag, or a move to another line of the same note such as a
reconcile regroup. So a `bob task reconcile` that runs while the card is open
never refuses a staged verdict. Any other change to the row is still refused
alone. A review-walk gesture advances once for its original landing and never
lands on a row resolved by the same commit.

### 12.23 SV — successor verdict vectors

These vectors are the shared contract for Bob's capture engine and the
Obsidian cycler. Bob-cli owns
`tests/fixtures/offer_close/vectors.json`; bob-plugins copies it byte for
byte. The cases pin eligibility, exact Done and Cancel task bytes, Cancel
Log behavior, recovery without cascading offers, selection conflicts, and
preimage refusals. Cancel cases take a `stamp` (`YYYY-MM-DD HH:MM`) beside
`today`; `[cancelled::]` stays `today`. Surface-only interaction cases are
covered by the surface that owns them and are marked UI-only in the fixture.

| # | Situation | Outcome |
| --- | --- | --- |
| SV1 | Eligible existing Ready task resolved Done | Root becomes `[x]`; `[completion:: today]` is written; no Work Log or freshness stamp |
| SV2 | Eligible task Cancelled with a nonblank reason | Root becomes `[-]`; `[cancelled:: today]` is written; stamped reason is prepended to the Cancel Log |
| SV3 | Cancelled with a blank reason and no Cancel Log | Root becomes `[-]`; no Cancel Log is created |
| SV4 | Cancelled with a blank reason and an existing Cancel Log | Root becomes `[-]`; stamped `🤷 no reason given` is prepended |
| SV5 | Resolved root has open subtask children | Only the root closes; children stay byte-identical and the close descriptor reports `· its 1 open subtask stays open` |
| SV6 | Eligible offer has no block ID | Its digest offer key revalidates and resolves the same row without minting an ID |
| SV7 | `project_finished` offer resolves its `^prj` as Done | Project task completes as `✓ Finishes ‹{P}› · {Status} → Done` in the same write pass; open project tasks stay open (`· its 1 open task stays open`) |
| SV27 | `project_finished` offer cancels its `^prj`, with one open resident and one cataloged open child project | `cancel_scope_note` reports `· takes its 1 open task and 1 sub-project with it`; the Done scope remains `· its 1 open task stays open` |
| SV8 | New-in-capture, recurring, muted, unsupported-status, or changed-identity row | Done and Cancel are unavailable with machine `refusal` plus Bob-authored human `why`; no write |
| SV9 | Done recovers a dependent | Dependent receives ordinary recovery and `[unblocked:: today]` when WRITE applies; consequence gains `· unblocks “{D}” · back tomorrow as a tickler`; it is reported `resolved_in_card`, never re-offered |
| SV10 | Cancel recovers a dependent | Same recovery and no-cascade behavior as SV9 with the Cancel consequence |
| SV11 | A verdict key is also selected by `-p` or the other verdict flag | `offer_verdict_conflict`; write-free refusal lists current eligibility |
| SV12 | `-p all` with one resolved row and one unmarked row | Only the unmarked selectable row is pulled in |
| SV13 | Capture verdict target changes before apply | Entire capture batch aborts without writes |
| SV14 | One Obsidian verdict target changes before apply (other than Bob's ordinary recovery) | That row is refused; unchanged rows may apply; predecessor stays closed |
| SV26 | Bob recovers an Obsidian verdict target before apply (status flip, `[unblocked::]` stamp, regroup) | The verdict applies to the recovered row. The receipt reports its current status. A row that also changed otherwise is still refused |
| SV15 | A review-walk landing resolves a row that would otherwise be next | The original gesture advances once and skips the resolved row |
| SV16 | Same initial vault, verdicts, and picks in dry-run and real capture | Planned JSON is identical apart from `dry_run` and preview wording |
| SV17 | Cancel with an authored reason and no Cancel Log | Root becomes `[-]`; a new Cancel Log is created with the stamped reason |
| SV18 | Resolved root has two open subtasks | Only the root closes; scope reports `· its 2 open subtasks stay open` |
| SV19 | Done recovers two dependents | Both recover with `[unblocked:: today]`; consequence gains `· unblocks 2 tasks · back tomorrow as ticklers` |
| SV20 | Done recovers a NEW dependent without `[fresh::]` | Dependent recovers without an `[unblocked::]` stamp (WRITE skip); consequence keeps `· unblocks “{D}”` with no tickler suffix |
| SV21 | Done recovers a scheduled-tickler dependent | Dependent recovers without an `[unblocked::]` stamp (WRITE skip); consequence keeps the unblock suffix with no tickler suffix |
| SV22 | Two roots jointly unblock one dependent | Each root alone recovers nothing; the joint close recovers one dependent with `[unblocked:: today]` |

### 12.24 JS — jump successor contract and vectors

`-j, --jump-offer <N|KEY>` pins one successor offer for navigation after
the capture. The pin does not change the selected offers or their verdicts.
Surfaces share these semantics: one pin per card, keyed by offer key, with
Ctrl+J toggling the highlighted row, moving the pin to another pinnable
row, or clearing it; only keyed selectable offer rows pin; the pin lives
as long as the card's marks, drops on a fail-closed refresh that loses
its key, and never arms the two-step Esc by itself.

On a `]s` landing, a committed pin parks the walk at the closed row's
neighbour instead of advancing; focusing the pinned task never stamps it.
It can be combined with `-p`, `-x`, and `-X`; a verdict wins for the
reported outcome (`done` or `cancelled`), otherwise a selected row reports
`pulled_in`, and an unselected row reports `left`. `-j` alone is not a
pull-in choice, so `--require-pull-in-choice -j KEY` still refuses with
`pull_in_choice_required` when offers exist.

A staged pin fires on every commit key:

| Staged | Enter / Return |
| --- | --- |
| nothing | pulls in the highlighted row |
| marks and/or verdicts, no pin | applies them |
| pin only | commits with no picks or closes, then jumps |
| pin + marks/verdicts | applies them, then jumps |
| Mac ⇧↩ | applies verdicts only, keeps the pin, and still jumps |
| Esc that closes the card | discards everything, including the pin; no navigation |

Exactly one landing per gesture. The pin replaces Mac Capture's open-notes
landing, parks a `]s` walk, and replaces project promotion's landing on
the new `^prj` line. Without a pin, today's behavior is unchanged.

Every successful preview and real capture advertises
`pull_in.jump: {"supported": true}`. When `-j` is supplied, the batch
adds this top-level object:

```json
"jump": {
  "key": "dev.md#^fixmig",
  "n": 2,
  "label": "Fix the migration",
  "outcome": "left",
  "landing": {
    "path": "/abs/dev.md", "relative_path": "dev.md",
    "role": "note", "label": "dev",
    "line": 42, "ref": "42:35a733bd", "block_id": "fixmig"
  }
}
```

`landing` is `null` when the committed row cannot be found again. That
does not fail or replay the capture. Bob resolves the target from final
staged text in this order: the task's routed move, its unique block ID
(including an ID minted by pull-in; a duplicated `^id` is missing), then
its cleaned description and settled ordinal among ID-less same-description
tasks (unrelated twins count; earlier twins that minted an ID this batch
do not). That ordinal is counted in the snapshot the offer was planned
against, then carried through later insertions; a stale final-text line
is never recertified. The counted ordinal out of range, or the row's own
line no longer matching that identity, yields `landing: null` rather than
another task's line. The landing's `line`, `ref`, and `block_id` come from that
final physical line; pre-write offer line numbers are not used. Dry-run
and real-run JSON have the same jump object. Human output adds
`↗ jump  “S”  dev.md:42`, or
`↗ jump target “S” not found after writes` when `landing` is `null`.

`offer_jump_stale` is a Usage refusal with exit 2. Its message starts
with the stale selector and then lists the current numbered offers; JSON
includes top-level `pull_in` and `offers`. It writes no vault files.

| # | Situation | Outcome |
| --- | --- | --- |
| JS1 | `-p none -j 2` on a recovering dependent | No pick; `outcome: "left"`; landing is the recovered open line (`[ ]`, plus `[unblocked::]` when WRITE applies) |
| JS2 | `-p 2 -j 2` | `pulled_in`; landing includes the minted block ID |
| JS3 | `-x 2 -j 2` | `done`; landing is the final `[x]` line |
| JS4 | `-X 1=why -X 2 -j 2`, with both offers in one note | `cancelled`; landing remains exact after the earlier Cancel Log shifts lines |
| JS5 | Pull in an inbox offer routed by `-i` | Landing follows the moved task to its destination note |
| JS6 | `-j 9`, or `-j` with a stale key | `offer_jump_stale`, exit 2, current `offers`, and byte-identical vault |
| JS7 | JS2 with `--dry-run` | Same `jump` object as the real run |
| JS8 | `-j 2` without `-p` when a choice is required | `pull_in_choice_required`; jump is not a choice |
| JS9 | `-j KEY` for an ID-less note-pull or keep-moving row beside a same-description twin | Landing uses cleaned description and settled ordinal among remaining ID-less twins |
| JS10 | Any preview with offers | `pull_in.jump.supported == true` |
| JS11 | Unrelated ID-less twin above the offered dependent, `-p none -j 1` | Landing is the dependent's line, not the twin's |
| JS12 | Three ID-less same-description dependents, `-p 1 -j 2` | Landing is the second dependent's post-write line |
| JS13 | Two ID-less same-description dependents, `-p 1 -j 2` | Landing found (line 2), not null |
| JS14 | Target identity cannot be settled | `landing: null`, exit 0, writes kept, lost receipt printed |
| JS15 | `-j 9` while offers exist | `offer_jump_stale`, exit 2, vault byte-identical |
| JS16 | Later item inserts a child above two ID-less Betas; `-j KEY` of the second (`-p none`, or `-p 1` of the earlier twin) | Landing is the second Beta's post-write line; unique `~2` key is unchanged |

### 12.25 Requirements on the successor card

Normative contract for requirement close on the managed Done successor
card. The reporting-model view is §12.5, CLI selection is §12.14, the
Obsidian picker model is §12.13 (v6), and the shared vectors are §12.26.
On any difference, this section governs. Recognition, layout, and the
drop/restore/carry writers it builds on are [Task
requirements](task-requirements.md) §§1–6; carry bytes follow that
document's Task Split rules (§6 there) and the RW/SP vectors — there is
no second carry or Cancel Log writer. Defaults never stamp requirement
completion: no `[fresh::]` or `[unblocked::]` is ever written for a
requirement verdict. Navigation picker v6 and the Bob Mac Capture
Pull-In card consume this protocol when available; older clients continue
with the defaults.

**Eligibility and collection.** Only a managed Done closing set is
audited: the root and the actual embedded or nested real tasks closed
with it, deduplicated in explicit closing order. Recurring owners are
skipped. Cancels, parked/kept/deferred links, automated closes,
reconcile, raw edits, and another card's offer-close verdict never open
another requirement audit. A `^prj` owner is eligible under the same
rule. Requirements are read from the owner's pre-close snapshot:
Pending includes flagged unknown marks as recognized by `task_reqs`;
excluded descendants are never Pending; a manual `[x]` is Met for that
row only. Depth above `MAX_REQ_DEPTH` (16) is reported as `req_depth`
and refused by writers, never truncated. Req-less closes keep the
no-extra-vault-scan path.

**Snapshot-bound identity.** The owner key binds the canonical task
identity to the complete pre-close owner-block preimage, so swapping two
identically labelled branches with different children across separate
preview and submit processes cannot alias:

```text
task_key = existing canonical note/task identity
owner.key = task_key + "@" + sha256(exact pre-close owner-block bytes)
row.key = owner.key + "/req/" + sibling_path + "~" + sha256(semantic_text)[0..8]
```

`semantic_text` is the req's text without its checkbox, then (in this
order) without its trailing `^anchor`, a valid
[req birth minute](task-instants.md#semantic-req-text)
(`[created_at:: YYYY-MM-DDTHH:MM]`), and a canonical note-stamp lead
(`*YYYY-MM-DD HH:MM* — `, signed or not). A req that `Ctrl+]` made from a
stamped note, or one that gained a birth minute, therefore keys the same on
the card, in its writes and landing, and in carry. Invalid fields,
date-colon leads, and malformed leads stay part of the text. The owner key still binds the exact owner-block
bytes, so any edit inside the block, a stamp or minute included, refuses as
`req_close_stale`.

The owner object also carries `task_key`, note path, block ID when
present, 1-based source line, and display text. An idless owner's
canonical identity uses the existing deterministic line/digest identity
conventions; no IDs are minted for a preview. Keys are opaque to
clients: implementations compare the complete supplied row key against
freshly enumerated rows, never the `/req/` suffix alone, and re-check the
same-key preimage between the probe and the final batch and again at
disk commit. Card numbers address the current command's probe only; a
client holding a card submits its opaque keys, including for the jump
pin. A two-process preview/edit/submit scenario is pinned in RV.

**Owner order, groups, and numbering.** Owners stay in explicit closing
order. Each owner with Pending rows gets one `requirements` group,
placed first on the card before every task-offer group. Rows list every
Pending req in document order at their actual depth, drawn with the
diamond (`◇` — depth never changes the glyph; indentation alone shows
depth). A normal CLI
preview and every `--req-choice` client share one number space with
requirements first; `-p all` never selects a requirement row. The legacy
handshake (`--require-pull-in-choice` without `--req-choice`) keeps
offer-only numbering, omits requirement groups from `pull_in.groups`,
still advertises `pull_in.reqs.supported`, and leaves requirements at
Met, so a task-offer number can never drop a req. Either way
`offer_count` counts actionable card rows and `picked_count` counts
actual pull-in links (including carry-pulled links), while `reqs.pending`
counts every pre-close Pending req, including descendants a later
verdict folds.

**Wire shape.** Requirement close is additive: existing task-offer
fields keep their meaning and old clients ignore what they do not know.
A supported response always includes
`pull_in.reqs: {"supported": true, "pending": N}`; older bobs omit the
object. `req_outcomes[]` reports applied verdicts in parallel with the
existing `offer_closes[]` and is omitted when empty. Requirement rows
are never inserted into `unblocked[]` as if they were recovered tasks,
and the existing capture item `requirements[]` (authored requirement
writes) is untouched.

Group discriminator: `group: "requirements"` with
`kind: "requirements"`. Clients switch on `kind` and fall back to
`group`; no other group carries `kind: "requirements"`.

| Field | Type | Notes |
| --- | --- | --- |
| `pull_in.reqs.supported` | bool | always `true` on a supporting bob |
| `pull_in.reqs.pending` | integer | pre-close Pending count, folded descendants included |
| `group` / `kind` | string consts | `"requirements"` / `"requirements"` |
| `owner.task_key` | string | canonical note/task identity |
| `owner.key` | string | opaque snapshot-bound owner key |
| `owner.path` | string | vault-relative note path |
| `owner.block_id` | string | `""` when the owner has none |
| `owner.line` | integer | 1-based pre-close source line |
| `owner.text` | string | display text |
| `copy.title` | string | `Requirements · “S”` |
| `copy.scope` | string | `1 requirement`, `{n} requirements`, or `{n} requirements in {b} branches` when more than one pending branch |
| `copy.why` | string | `Met when it closes, unless you say otherwise` |
| `copy.history` | string, omitted when all zero | `· {d} dropped earlier · {c} carried earlier · {m} met earlier`, zero segments omitted; counts explicit historical states, never excluded descendants |
| `copy.footer` | string | `⌃X met · ⌃⇧X drop · ⌃⇧T own task · space pull in · ⌃J jump` |
| `copy.hint` | string | `-k N own task · -X N[=why] drop · -p N pull in` |
| `copy.glyph` | string const | `"requirement"` (a semantic token like `relation` and `note_pull`, never a drawn mark) |
| `folded` | object, omitted when empty | `hidden` counts dropped+carried+met history; remaining counts are `0` |
| `offer.key` | string | opaque row key |
| `offer.n` | integer | 1-based card number in this probe |
| `offer.group` | string const | `"requirements"` |
| `offer.selected` | bool | `true` only when the row is carry-pulled |
| `offer.destination` | object | present but unused on requirement rows (empty placeholder, `entry_role: "slot"`) |
| `offer.block_id_needed` | bool | always `false`; offer-close `close` descriptors never attach to requirement rows |
| `req.owner` | string | the owner key |
| `req.path` | string | 1-based sibling path (`"1"`, `"1.2"`) |
| `req.depth` | integer | exact depth, 1 for a direct child |
| `req.parent_key` | string, `null` at depth 1 | the parent row's key |
| `req.text` | string | the row's `semantic_text`: no anchor, valid birth minute, or converted note lead |
| `req.created_at` | string, omitted when absent | the req's valid [birth minute](task-instants.md#requirement-readers) (`YYYY-MM-DDTHH:MM`) |
| `req.line` | integer | 1-based pre-close source line |
| `req.state` | string const | always `"pending"` on a listed row |
| `req.pending_descendants` | integer | Pending count below this row |
| `consequences.met` | string | `Met when it closes, unless you say otherwise` |
| `consequences.drop` | string | `⊘ Dropped “T”` |
| `consequences.carry` | string | `→ “T” is its own task now` |
| `consequences.carry_pulled` | string | `→ “T” is its own task now · pulled in` |

`req_outcomes[]` rows carry `n` (the row's card number; a Met receipt
uses its group's first row number), `key` (the row key, or the owner key
for a Met receipt), `owner_key`, `owner_task_key`, `path`, `text` (the
row's `semantic_text`, or the owner's display text for a Met receipt),
`verdict` (`"met"`, `"drop"`, `"carry"`, or `"carry_pulled"`), `reason`
(present only on a drop with a nonblank, whitespace-collapsed reason),
`carried` (present only on a carry: `path`, `block_id`, 1-based `line`
of the created task), `pulled` (bool), and the bob-authored `message`
receipt. The Met receipt aggregates one owner (`met_count` is a
crate-private count, never serialized).

**Verdicts and conflicts.** The four verdicts are Met, Drop, Carry, and
Carry plus pull-in. The CLI accepts final choices rather than replaying
keystrokes; repeating an interactive verdict returns to Met, and changing
it replaces the verdict. Identical repeated carry picks are idempotent.
Default and explicit Met write no requirement bytes: the owner closes
`[x]` and Pending reqs stay `[ ]`. Drop rewrites only the selected root
to `[-]` with the standard Cancel Log for an optional reason; Carry
creates exactly one real task plus a `[>]` stub for each disjoint
selected branch, with notes, anchors, and descendant history travelling
under the existing Task Split rules and no dependency invented. NOTES
appears only when notes are filed into it. Carry plus pull-in additionally
links the new task at the ordinary successor destination, raises it to
Next and [stamps it fresh](freshness.md#today-links), never through a new
public destination flag: when no valid destination exists the whole batch
refuses instead of silently downgrading. Carry without pull-in leaves the
new task unlinked. Mark-all selects ordinary eligible offers only.

An ancestor Drop or Carry owns its branch: a descendant explicit verdict
conflicts as `req_verdict_overlap`, while a navigation-only descendant
pin stays allowed. Default Met descendants are not explicit choices.
Staging a structural verdict folds descendant rows into
`· {k} nested go with it`; restoring Met unfolds them with staged choices
retained. Folding is display state, never silently discarded selection: a
hidden conflicting choice is refused before any write, and overlap is
resolved before planning any writes. Row kind decides every flag (§12.14):
combine `-k` with `-p` on one requirement, or mix `-p`/`-x`/`-X` verdicts
on one row, and the write-free refusal is `offer_verdict_conflict`. A
stale keyed replay — reordered, re-indented, edited-duplicate, or
disappeared rows, or duplicate closing owner identities — refuses as
`req_close_stale` with a `current` recovery payload carrying the fresh
groups and current numbered rows. `-j` alone never acknowledges a card
demanding a choice (`pull_in_choice_required` still fires).

**Receipts and copy.** Every string below is frozen and pinned in RV;
the JSON `message` and the human line report the exact committed outcome
(or its dry-run `would` form — dry runs plan the same successor changes
as real runs and differ only in `dry_run` and preview wording):

| Where | Text |
| --- | --- |
| Receipt, Met | `✓ {n} requirements met with “S”` (the human line and the receipt are the same line; dry run `would meet {n} requirements with “S”`) |
| Receipt, Drop | `⊘ Dropped “T”`, plus `· “reason”` when nonblank (dry run `would drop “T”` plus reason) |
| Receipt, Carry | `→ “T” is its own task now` (dry run `would make “T” its own task`) |
| Receipt, Carry plus pull-in | `→ “T” is its own task now · pulled in` |
| Overlap refusal | `“{ancestor}” already takes this branch — restage it as met to choose here` |
| Drop prompt | `Why drop it? (optional)` |
| Fold line | `· {k} nested go with it` |
| Card summary | `reqs ✓{met} ⊘{dropped} →{carried}` |
| Jump hint | `↗ jumps to the requirement — ⌃⇧T makes it a task` |
| Accessibility | `requirement, level {depth}, {will be met \| will be dropped \| …}` naming the semantic state and exact depth |

Human output prints each requirement group first with its title, scope,
history, indented rows (capped glyph run, card number, text), and hint
line, then outcome lines per receipt above. Excluded or carried
descendants are never counted as Met.

**One commit, then placement and jump.** Capture has one all-or-nothing
commit: a stale row, overlapping structural choices, a missing
destination, or a failed guard leaves every vault file byte-identical —
this includes stale repair-file or file-set changes discovered mid-write.
Drops apply through their guarded note text; disjoint carries apply
bottom-to-top with composed coordinates and preserved preimages, and the
existing close code keeps its equivalent final ordering without folding
a capture-created task into a blanket close. Known internal
transformations (a carry's own `[>]` stubs, drop Cancel Logs, link
repairs, inbox routing, daily-owner moves) are never mistaken for
external staleness, and nothing is matched by label. `req_outcomes[]`
returns the moved-line and created-task identities; exclusion and
folded-descendant rules from collection apply.

A jump pin resolves after all planned writes and routing: the new task
for a carried root, the move-mapped line for a descendant moved with an
ancestor, the requirement's own final line otherwise — composed across
carry descendant moves, preceding drop-log insertions, other disjoint
carries, and inbox-route moves. An ambiguous or lost pinned target
refuses before commit; a settled-but-missing target lands as
`landing: null`, never on a same-text neighbour or a req stub when the
created task was requested. The one-pin and walk-park contract is
preserved: bob-cli returns the landing while clients own focus and walk
state. Jump shapes, outcomes, and the `offer_jump_stale` refusal follow
§12.24, with requirement rows as first-class pinnable rows.

A mixed card with one carried branch reports both families side by side:

```json
"pull_in": {
  "supported": true, "offer_count": 3, "choice": "subset",
  "picked_count": 2,
  "reqs": {"supported": true, "pending": 2},
  "groups": [
    {"group": "requirements", "kind": "requirements",
     "owner": {"task_key": "sase.md#^ship", "key": "sase.md#^ship@…",
               "path": "sase.md", "block_id": "ship", "line": 1,
               "text": "Ship parser"},
     "copy": {"title": "Requirements · “Ship parser”", "scope": "2 requirements",
              "why": "Met when it closes, unless you say otherwise",
              "glyph": "requirement",
              "footer": "⌃X met · ⌃⇧X drop · ⌃⇧T own task · space pull in · ⌃J jump",
              "hint": "-k N own task · -X N[=why] drop · -p N pull in"},
     "rows": [
       {"offer": {"key": "sase.md#^ship@…/req/1~abcd1234", "n": 1,
                  "group": "requirements", "selected": true},
        "req": {"owner": "sase.md#^ship@…", "path": "1", "depth": 1,
                "parent_key": null, "text": "Handles empty input",
                "line": 2, "state": "pending", "pending_descendants": 0},
        "consequences": {
          "met": "Met when it closes, unless you say otherwise",
          "drop": "⊘ Dropped “Handles empty input”",
          "carry": "→ “Handles empty input” is its own task now",
          "carry_pulled": "→ “Handles empty input” is its own task now · pulled in"}},
       {"offer": {"key": "sase.md#^ship@…/req/2~ef567890", "n": 2,
                  "group": "requirements", "selected": false},
        "req": {"owner": "sase.md#^ship@…", "path": "2", "depth": 1,
                "parent_key": null, "text": "Handles unicode",
                "line": 3, "state": "pending", "pending_descendants": 0},
        "consequences": {
          "met": "Met when it closes, unless you say otherwise",
          "drop": "⊘ Dropped “Handles unicode”",
          "carry": "→ “Handles unicode” is its own task now",
          "carry_pulled": "→ “Handles unicode” is its own task now · pulled in"}}
     ]},
    {"group": "hand_off",
     "copy": {"title": "Hand-offs", "glyph": "hand_off"},
     "rows": [{}]}
  ]
},
"req_outcomes": [
  {"n": 1, "key": "sase.md#^ship@…/req/1~abcd1234",
   "owner_key": "sase.md#^ship@…", "owner_task_key": "sase.md#^ship",
   "path": "1", "text": "Handles empty input",
   "verdict": "carry_pulled",
   "carried": {"path": "sase.md", "block_id": "empty-input", "line": 12},
   "pulled": true,
   "message": "→ “Handles empty input” is its own task now · pulled in"}
]
```

The unchosen second req stays `[ ]` under the closed owner and needs no
receipt; a req-only close reports the aggregated Met receipt instead
(§12.5). Human output for this card prints the requirement group, then
`→ “Handles empty input” is its own task now · pulled in`.

### 12.26 RV — requirement close vectors

`tests/fixtures/req_close/vectors.json` (with its `README.md`) is the
single source of truth for close-card row building, verdicts, writes,
placement, and jump landings. Bob-cli owns the file; clients copy it
byte for byte — a behavior change edits the contract and the fixture
together. `schema_version` is currently `1`; every case carries `id`,
`family`, `title`, and `expect`, and `copy` freezes the canonical
strings every surface spells the same way (§12.25). RV cases never
duplicate the RQ/RL/RW/SP fixtures: those stay authoritative for the
recognizer, layout, writers, and carry primitives.

| Family | Cases | Pins |
| --- | --- | --- |
| `rows` | RV1–RV11 | three depths, mixed indentation, notes interrupting ancestry, nested real-task owners, recurring exclusion, resolved folds, flagged marks, no pending rows, multiple closing owners in close order, duplicate labels with distinct keys, identical owner-block hashes distinct through `task_key` |
| `choices` | RV12–RV19, RV44 | every same-row final verdict pair, ancestor structural choice versus explicit descendant choice (including across a hand-ticked intermediate), navigation-only descendant pin, requirement-first shared numbering with mark-all exclusion, fold/unfold with retained staged choices, disjoint multi-owner choices, stale replay after same-text branch reorder, duplicate closing owner identities |
| `writes` | RV20–RV28 | depth-1 and nested leaf/branch carry bytes, disjoint mixed carry/drop, carry with notes, anchor reuse, no-op Met bytes, drop with a stamped Cancel Log reason (`input.stamp` beside `input.date`), cross-note daily carry; transaction cases inject stale source/destination/repair-file and file-set changes and require byte-identical vaults |
| `placement` | RV29–RV35 | pulled carry linking at slot, inherit, closing continuation, implicit fallback, and inbox-route destinations; Next and stamped fresh; card-order links for several carries; the no-destination whole-batch refusal |
| `jump` | RV36–RV43 | landing on the created task, on the move-mapped line with an ancestor, after sibling carries, drop logs, dropped ancestors, and inbox-route renames; identity (not label) landing between same-labelled carried branches; pin-only commits writing nothing; null landings |

The two-process preview/edit/submit staleness proof, toggle/fold
selection-state transitions, and every canonical copy string live in the
`choices` family; the exact committed bytes and receipts live in
`writes`. Rust runs them through the fixture loader and focused planner
tests; no network, real vault, or UI is needed.

## 13. Project dependencies

A project's (`^prj`) prerequisites live on its ordinary Depends-On
first-child line, and its date as an inline `[scheduled::]` on `^prj`.
While `^prj` has its own reason to be Blocked — an open projected
prerequisite, or a future inline `scheduled` — every open task in its
note is Blocked `[?]` and tagged `#prj_is_blocked`. No Blocked task
keeps a Task Link under today's open Pomodoros: the link is consumed
(prerequisites promoted, link removed, emptied Pomodoro deleted).
Ordinary tasks, including ordinary tasks inside project notes, keep
the Depends-On line and R1–R10 unchanged. `^prj` uses those same
R-rules: no R0, no D3, and no R2 exception. Blocking also cascades
to sub-projects: a blocked project's descendant project notes
inherit its `^prj` reasons through `parent:` (§13.1, §13.3).

Implementations copy the PD tables in this section into their tests,
citing the vector id in a comment. If an implementation disagrees with
a vector, fix this section first in the same change. `[unblocked::]`
vectors live in [freshness.md §10b](freshness.md#10b-ub-unblocked-vectors).

### 13.1 Vocabulary

- **Project dependency:** a dep link on a Project Task's (`^prj`)
  Depends-On line. Project reasons are `^prj`'s own reasons.
- **Project (`project(T)`):** the note T lives in, or the owner of the
  idea note T lives in, when that note is `type: project`, has a non-terminal status, has exactly one open
  `^prj`, and is not a canonical daily note (`YYYY/YYYYMMDD.md`).
- **Resident task:** every recognised open `#task` line physically in
  the project note or its [idea note](idea-notes.md) except `^prj`,
  including nested and `#ref` tasks. Fenced, blockquoted, and
  custom-status lines are excluded. Residence is physical; the cascade
  through `parent:` below is the one exception.
- **Parent (`parent(K)`):** the note named by K's frontmatter `parent:`,
  read as one scalar wikilink (alias and heading dropped, any path
  kept) and resolved like the note index (exact vault-relative path,
  else the unique case-insensitive basename among scanned notes).
  Unresolved, ambiguous, list-form, or K itself → no parent.
- **Ancestors (`ancestors(K)`):** `parent(K)`, `parent(parent(K))`, …
  while each is `project(·)`, stopping at the first note that is not,
  at a repeat (cycle), or at depth 16.
- **Descendants (`descendants(N)`):** every project K with
  N ∈ `ancestors(K)`.
- **Inherited reasons (`inherited(K)`):** for each A in `ancestors(K)`,
  nearest first, with `own_reasons(^prj` of A`) ≠ ∅`: the
  `project_dependency` / `project_schedule` reasons that name A.
- **Project reasons (`project_reasons` / `blocked(P)`):** `own_reasons`
  of P's `^prj` union `inherited(P)`. Internal targets are never
  projected, so they never contribute.
- **Own reasons (`own_reasons(T)`):** open prerequisites projected from
  T's Depends-On line (`local_dependency`) union `{ T.scheduled > today }`
  (`local_schedule`).
- **Consumption:** promoting a Blocked task's open prerequisites along
  `edges(T)`, then removing its live Task Links under today's open
  Pomodoros, then running the empty-Pomodoro rule.
- **`#prj_is_blocked`:** machine-owned tag on every open resident of a
  blocked project, and on the `^prj` of a project that inherits a
  reason from an ancestor (§13.7). A `^prj` carries the tag ⇔
  `inherited(K) ≠ ∅`.

### 13.2 Storage

The `^prj` line is an ordinary task:

```markdown
---
type: "[[project]]"
status: wip
---

- [?] #task #prj Apply to DataBricks NYC role(s)! [fresh:: 2026-10-12] [scheduled:: 2026-10-20] #hide [dependsOn:: job__update-linkedin] ^prj
  - ⛓️ **DEPENDS ON:** [[job#^update-linkedin]]

## Tasks

### Blocked

- [?] #task #ref [[…|…]] #prj_is_blocked ^ref-databricks-nyc-cv-and-role-pitches
```

- **Prerequisites.** `^prj`'s prerequisites sit on its ordinary
  Depends-On first-child line, exactly as on any task. They are
  reconciled by R1–R10. That line is first, or second after a
  `❌ **CANCEL LOG**` child. A BLOCKS line, when present, sits after
  the Depends-On subtree. The host's `## Projects` catalog is a separate
  section; sync retires legacy Sub-projects rows there.
- **Date.** The project date is `^prj`'s inline `[scheduled:: YYYY-MM-DD]`,
  placed like any task's schedule. Neither field lives in frontmatter.
- **Hoist.** `bob projects sync` hoists any leftover frontmatter
  `scheduled` onto `^prj` and deletes the key:
  - frontmatter wins when both exist;
  - terminal projects are left alone;
  - an invalid value stays in place with a warning.

  The hoist is permanent, which also makes it a shim for old nav
  builds and Properties edits. Report it as
  `hoisted_project_schedules`.
- **Internal targets.** A `^prj` link to a task in its own note or idea
  note is a guaranteed deadlock: pickers refuse it; reconcile keeps the link on
  the line but does not project it into `[dependsOn::]`, and warns
  `project_internal_dependency`; JS project tests already ignore the
  project's own ids.

### 13.3 Effective blocking

```text
own_reasons(T)  = open prerequisites projected from T's Depends-On line   (local_dependency)
                ∪ { T.scheduled > today }                                 (local_schedule)
project(T)      = the note T lives in, or the owner of the idea note T lives in, when:
                  type project, non-terminal status, exactly one open ^prj, not a
                  canonical daily note
blocked(P)      = own_reasons(^prj of P) ≠ ∅ OR inherited(P) ≠ ∅
                  (internal targets never projected)
^prj of K is Blocked ⇔ own_reasons ≠ ∅ OR inherited(K) ≠ ∅
                  (it reports inherited reasons naming A, never itself)
resident T of K is Blocked ⇔ own_reasons(T) ≠ ∅ OR blocked(K)
                  → project_dependency / project_schedule
edges(T)        = T's own dep links ∪ (T is a resident ? ^prj's projected links : ∅)
                  ∪ (T is ^prj(K) or a resident of K ? projected links of every
                     ^prj(A), A ∈ ancestors(K) : ∅)
internal(^prj N)= targets in N's own note, its idea note, OR any descendant of N
                  (idea notes included): kept on the line, never projected into [dependsOn::], warn
                  project_internal_dependency, refused by pickers and capture &
```

- **Residents** are every recognised open `#task` line physically in
  the note or its idea note except `^prj`, nested and `#ref` tasks
  included. Fenced, blockquoted, and custom-status lines are excluded.
- **The cascade.** A sub-project inherits every ancestor's `^prj`
  reasons through `parent:`, recursively: the inheriting `^prj` and
  every open resident are `[?]` and tagged. Each cycle member inherits
  from the others' own reasons, never from itself; reconcile warns
  `project_parent_cycle` once per cycle.
- **`^prj` reports own plus inherited reasons.** It never gets a
  `project_*` reason that points at itself.
- **Derive from reasons, never from the `[?]` cache.** A hand-set `[?]`
  on `^prj` blocks nobody.
  - JS immediate paths may use `^prj`'s `[?]` as the "will the project
    still be blocked" shortcut.
  - JS paths use the resident's own `#prj_is_blocked` tag as the "this
    resident is project-blocked now" signal.
  - Engines that do not walk the tree read a tagged `^prj` as an extra
    project reason naming `parent(K)` (the tag proxy).
- **Recovery** happens only when every reason, own and inherited, is
  gone. The task returns to its existing derived rank. No previous
  status is stored. Lanes do not survive Blocked, now project-wide.
- **Reasons are reported, not stored.** The kinds are
  `local_dependency`, `local_schedule`, `project_dependency`, and
  `project_schedule`, with project path, open ids, and date. A
  `project_*` path may now name an ancestor that owns the reason. They
  appear in reconcile JSON, capture JSON, and plugin notices.
- **ADJ-11.** Dependency promotion never raises a `^prj` target into a
  lane, but the walk continues through it to that project's
  prerequisites. A direct Task Link raises `^prj` to Next like any
  other task.
  Residents of a depended-on project are not promoted.
- A terminal project (`status: done` or `canceled`) is not
  `project(T)`, so the chain stops at the first non-project note: its
  descendants inherit nothing from above it. A note with more than one
  open `^prj` is not a project under this rule. A canonical daily note
  typed `project` is ignored.

### 13.4 Promotion

`edges(T)` is the promotion, recovery, and R7 graph.

- A live-or-blocked Snoozed row contributes a recovery-only Next rank to
  its directly resolved task. Reconcile merges that rank with activity
  recovery using the strongest legitimate status; it does not add the task
  as a promotion root, traverse its prerequisites, or create a Pomodoro
  reference. Derived blocking still wins, and an ordinary Ready task is
  never promoted by Snoozed membership.
- Dependency promotion never raises a `^prj` target into a lane.
  ADJ-11 governs that rule. A direct Task Link raises a `^prj` to
  Next like any other task, including the §12.10 close-gesture pull-in.
- The walk continues through that `^prj` to the depended-on project's
  own Depends-On links.
- Ancestor edges: a `^prj` and its residents also link to every
  ancestor `^prj`'s projected targets. This feeds promotion,
  consumption seeds, and R7 cycle detection.
- Residents of a depended-on project are not promoted.
- Adding a project dependency from the keymap **transfers
  commitment:** each open prerequisite rises to at least the strongest
  lane among `^prj` and its residents. That transfer never lands on a
  `^prj` target.

### 13.5 Consumption

**Scope.** Every effectively Blocked task, not only project residents.
Only live (unstruck) Task Links under **today's open** Pomodoros.
Closed entries, `🍅` history, other days, and dependency links are
never touched.

**Removal (reconcile).** Reconcile matches by resolved identity —
vault-relative path plus block ID. A childless link-only bullet is
removed. A link-only bullet with authored children keeps its marker,
indentation, and children, replacing the link with the task's clean
display text (PDL8). A prose bullet loses only the link token (PDL6).
Reconcile deletes an entry only when that pass started with a child
and removed its last child; an already-childless placeholder stays
(PDL9). Alias, basename, path, case, and local-link spellings that
resolve to one identity are all consumed (PDL10).

**Removal (plugins).** A link-only bullet is removed with its subtree
(PDL7); otherwise only the link token is removed (PDL6). Plugins
continue to match their current literal route form until the plugin
parity phase lands.

**Removal (capture).** Capture matches live links by resolved
identity — vault-relative path plus block id — so aliases,
`[[#^local]]`, basename, path, and case spellings all match (PDL10).
A childless link-only bullet is deleted. A link-only bullet with
children keeps the marker, indentation, and children, replacing the
link token with the task's clean display text: checkbox, tags, inline
fields, and `^id` stripped, and only `[[…#^…]]` block links flattened
(PDL8). A prose bullet
loses only the token (PDL6). An entry is deleted only when this
capture emptied it: it had a child list item before and none after,
judged after all of the item's edits, including a running timed
entry (PDL9). Unrelated childless placeholders stay. Every consumed
link is a `consumed_links[]` row; every deleted entry appears in
`pomodoro_blocks` with `removed: true` (PDL11). Reconcile keeps
the same PDL8–PDL10 behavior.

**Completion retirement.** `task_complete` uses resolved
`(path, block ID)` identity for its completed set and link statuses.
It removes an entry only when that completion batch removes its last
child; unrelated childless placeholders stay. A closed Pomodoro with
a recorded span, `[t::]`, or `[off::]` is retained even when empty, so
its recorded time remains in the ledger.

**Promotion seed.** Before removal, the link seeds promotion exactly
as a surviving link would, along `edges(T)`, so the task's open
prerequisites (own plus inherited) rise to at least Next.

**Final-state test.** A link whose target's last reason clears in the
same run is kept.

**Gesture rule.** Any gesture that would create or keep a live link to
a task that is Blocked after the gesture follows one rule:

- only the task's **own** future `scheduled` blocks it → pull forward
  as today (retire the schedule, link it);
- a dependency or project-dependency reason → capture may drop the
  dependent's own open prerequisites under §13.5.1; otherwise do not
  link, promote the open prerequisites (own plus inherited), and report
  it;
- a `project_schedule` reason without a dependency reason → do not
  link; report the project date;
- **refinement: a `^prj` target whose only reason is its own date** →
  refuse, with "move the project date from the `^prj` Schedule
  action". This is never a pull-forward, which would silently unblock
  the project and strand residents' copies.

Capture never creates a linked `[?]` task: it creates it unlinked and
reports `not_linked` with the reasons. Links under a Pomodoro the same
gesture closes are history, not live links.

A `:id` item that is the dependent of a same-capture edge written after
the item was staged (a forward `&`, a later `*-` / `*^id`, or an earlier
forward `*^id`) follows this rule without dropping those new
prerequisites: it stays unlinked, Ready prerequisites rise to Next, and
JSON reports `link_guard` with reason `local_dependency`. See
[Dependencies within one capture](capture.md#dependencies-within-one-capture).

A new project's tasks and the tasks moved into it follow the same rule one by
one. A blocked task stays unlinked and is not offered, its prerequisites are
kept and rise to Next (never a `^prj`), and its siblings are linked as usual.
JSON reports each such task in `project_note.task_link_guards[]`; a project
that is blocked as a whole reports the item's `link_guard`.

### 13.5.1 Capture drops its own prerequisites before linking

Capture link gestures may link an existing task that is Blocked only by
its own open prerequisites by removing those prerequisites from its
Depends-On line and `[dependsOn::]` field, then running the ordinary
link gesture. The task is unblocked before its Task Link is added. This
applies to solo `@route:id` / `^route:id`, `@route+id!`, Ensure Next,
and link-then-close. A single own future `[scheduled::]` may accompany
the dependencies and is retired by the existing pull-forward path.

The drop is capture-only. It requires a local dependency reason, no
project or inherited project reason, a target other than a recognised
project's `^prj`, no unsupported multiple future schedule fields, and
exactly one accepted managed Depends-On child. If any gate fails,
today's consumption or project-task refusal remains in force. When a
local dependency reason prevents a drop, `link_guard.drop_refused`
reports `project_blocked`, `project_task`, `schedule`, or
`dependency_line`, and the human detail says why the prerequisites
were kept.

The writer removes every link to each open own prerequisite, including
duplicate links. Kept links remain verbatim and in order; prerequisite
task lines are never edited; the drop removes the dependent from each
prerequisite's BLOCKS line (§14). Their corresponding IDs are removed
from the dependent's `[dependsOn::]` field, while unrelated and
historical IDs remain. An empty Depends-On line and field are removed. The dependent is
stamped fresh, then the ordinary capture link write runs in the same
staged batch; a later failure leaves the drop unapplied. No
`[unblocked::]` is written because a successful link puts the task in
Next. Dropped links are reported in `dropped_dependencies` and human
output; the task itself does not keep a history edge. Plugins retain
the PDG1 consumption behavior.

**Pipeline.** Compute the final Blocked set (with project reasons),
then plan the ledger in this order: dedupe, remove canceled links,
**consume blocked links**, retire completed links and repair markers,
remove empty Pomodoros. A second rewrite pass after transitions is an
accepted alternative. Either way: dry-run output equals the live
write, and a second run changes nothing (except the daily-note
exception below).

**Known exception.** A prerequisite in a canonical daily note promoted
only by consumption follows the sticky-lanes R9 carve-out and may
clear on the next run.

### 13.5.2 Capture star-blocks execution vectors (ST)

Capture `*note:block-id` makes N a prerequisite of T. The grammar,
wire names, and human lines live in `docs/capture.md`. Existing-task owner
behavior and its RX/RXC vectors are documented in
[Relating existing tasks with `&` and `*`](capture.md#relating-existing-tasks).
Parse vectors **STP** are the grammar-table rows there. These **ST** rows are the
capture-link execution contract.

| # | Situation | Outcome |
| --- | --- | --- |
| ST1 | `N *T`, T Ready and unlinked | N `[ ]` with a minted `^id` and a BLOCKS line; T's Depends-On gains N; T `[?]` and fresh |
| ST2 | T `[*]`, linked under the running entry, which has other children | link removed; entry kept; N `[*]` |
| ST3 | T `[/]`, the running entry's only child | link removed; entry deleted and reported (`removed: true`, `(running)`); N capped at `[*]` |
| ST4 | T's link bullet has authored child notes | bullet becomes T's plain text; children and entry kept (`notes_kept`) |
| ST5 | nested T; the ledger link is a basename or alias spelling | consumed by identity |
| ST6 | `N @mac_inbox:id *T` | N linked into the session first; T's link consumed; session kept |
| ST7 | an unrelated childless placeholder entry | untouched by capture |
| ST8 | `^prj` T | residents `[?]` plus `#prj_is_blocked`; their links consumed; `blocked_residents` reported |
| ST9 | `^prj` T while N lands in that project or a descendant | refused; vault byte-identical |
| ST10 | `N *T &T`; an existing owner that already depends on T; transitive and cross-item cycles | refused; vault byte-identical |
| ST11 | T closed, in a daily note, in `done/`/`_templates`/fenced code, self, or with two or malformed Depends-On lines | refused with a teaching error |
| ST12 | repeat `*T` on an existing owner already on T's line; a second live run | `already_present`; no-op |
| ST13 | `N *T1 *T2 *T1` | T1 then T2; the duplicate is a no-op |
| ST14 | `N &P *T` | T → N → P; N `[?]`; T `[?]` |
| ST15 | `dependencies.blocks_lines: false` | N still gets an ID; no BLOCKS line |
| ST16 | `N *T` then a later item `@T-route:T-id` | N dropped from T's line (capture-link-drops); final preview accurate |
| ST17 | `N *T` vs the two-item `N @mac_inbox^id` + `&mac_inbox:id @T-route+T-id`, T Ready or Next | identical vault diffs apart from the ID |
| ST18 | any ST vector, dry run vs live run | identical JSON apart from `dry_run` |
| ST19 | `*T @route+id`, and `Note text @route+id *T` | owner gets the normal §5 transfer (may become `[/]`); sub-bullet added |
| ST20 | `*T` adds N as T's prerequisite while T has a plain LINKS entry to N | the plain LINKS entry and writable generated LINKED FROM mirror are absorbed in the same batch; capture reports `source_waits_on_target` (the absorbed link's source, T, waits on its target, N) |

### 13.6 Guards

- Pickers refuse `^prj` targets inside the same project note, and
  targets inside any descendant of the project ("inside a sub-project
  of this project"). A `^prj` that depends on its own sub-project's
  task would block that task forever — the same guaranteed deadlock
  §13.6 already prevents for same-note targets. A hand-authored
  internal target stays on the line, is not projected onto
  `[dependsOn::]`, and warns `project_internal_dependency`, naming the
  sub-project for descendant targets.
- Cycle detection (reconcile R7, capture, nav stage) includes the
  implicit resident → `^prj` edges. Longer cycles keep the R7
  behavior (keep and warn).

### 13.7 `#prj_is_blocked`

**Rule.** An open resident of a blocked project carries exactly one
`#prj_is_blocked`, and a `^prj` carries it ⇔ it inherits a reason
from an ancestor. No other open task carries it.

- Closed lines are never edited; a tag left on a closed line is
  accurate history.
- Every open resident is tagged, including residents that also have
  their own reasons (`tag_scope = every_resident`).
- An inheriting `^prj` is tagged exactly once; placement is as PDT9.

**It is machine-owned derived state,** like `[?]` and `#hide`.

- **Reconcile is the authority.** It adds the tag, and strips it from
  open lines that no longer qualify (moved out, project unblocked,
  project terminal, hand-copied, or a `^prj` whose ancestors cleared).
- **The Task Card subtree pass is the immediate cascade writer.**
  After a Depends on edit — or a Schedule edit — to N's `^prj`, it
  blocks and tags N's descendants top-down in the same gesture, and
  recovers them when N's last reason clears (§13.10). The Blocks stage
  (§15) runs the same pass for each project it picks as T.
- **Same-note writers keep their own note current in the same
  write** wherever they flip a resident: capture (`&` on `^prj`, new
  tasks into a blocked project); nav (the Depends on stage on `^prj`,
  the Blocks stage when a `^prj` is the picked T, Ctrl+Shift+M,
  conversion); and cycler/capture recovery of residents.
- **Every other cascade write defers to reconcile.** Capture `&` on
  `^prj`, close recovery, Alt+`]`/Alt+`[` on a `[?]` `^prj`,
  Ctrl+Shift+M, conversion, and new child projects respect the tag
  proxy but write no descendant note: a close that unblocks a project
  leaves its descendants tagged until the next reconcile (≤ 15 minutes
  on the MacBook cron), which re-derives them.
- A missed immediate write is repaired within one reconcile interval.

**Placement.** Use `projects/edits.rs` `task_metadata_insertion_offset`,
which puts it after the fields and before `^id`. Both Rust parsers and
the freshness placement rule already treat trailing tags as part of
the Tasks suffix. In reconcile, tag edits are line rewrites and count
as structural, so the quiet period applies.

**Matching hazards.**

- Tasks and Dataview `tags include #prj` is a substring match.
  Document it; no vault query depends on it today.
- Every engine's own `#prj` / `#prj_is_blocked` matching must be
  token-bounded. Each phase audits its engine.
- Add the tag to `projects/tags.rs`' description strip list.

### 13.8 Project schedule side effects

- **Propagation stays residence-only.** Sync and nav still copy the
  date onto residents, raise-only, but now read it from `^prj` inline.
  Project dates are never propagated to descendant notes.
- **Move-earlier fix (nav only):** when a gesture changes `^prj`'s
  date from P_old to P_new, also replace residents' copies that are
  exactly P_old. Ctrl+D already removes copies by exact value.
  - Rust sync cannot know P_old. A hand edit that moves the date
    earlier keeps the old copies; that is a known limit.
- **`#hide` forcing** for a future date stays in sync.
- **Stamps:** `^prj` follows the normal stamp rule. The
  "project-frontmatter edits never stamp" carve-out is gone.
- **Due or deleted dates follow `^prj` status.** Residents lose
  `#prj_is_blocked` when `^prj` leaves Blocked. A closed Depends-On
  history line does not keep the tag. Residents keep it while `^prj`
  stays `[?]` (an open prerequisite or a still-future date). Reconcile
  repairs the tag once the last remaining reason clears.

### 13.9 Outputs and warning kinds

Additive reconcile output:

- `consumed_blocked_references`: `{path, line, pomodoro, task, reasons, promoted[]}`
- reason kinds on `marked_blocked` / `unblocked`:
  `local_dependency`, `local_schedule`, `project_dependency`,
  `project_schedule`
- `prj_is_blocked_tags_added`, `prj_is_blocked_tags_stripped`
- `unblocked_fields_written`, `unblocked_fields_pruned`

Additive `bob projects sync` output:

- `hoisted_project_schedules`

A `project_*` reason's project path may name an ancestor that owns
the reason, not the note the blocked task lives in.

Warning kinds:

- `project_internal_dependency`
- `project_parent_cycle` (once per parent cycle, naming every member)

### 13.10 Gestures on `^prj`

Space → Depends on on `^prj` (and a Task Link to `^prj`) edits
its Depends-On line plus resident side effects. One write: the line,
the `^prj` `[dependsOn::]` field, set `^prj` and every open resident
to `[?]` when any target is open, tag residents `#prj_is_blocked`,
consume their live links, transfer commitment, and — only when `^prj`
itself was `[?]` before the gesture — recover the tagged residents
with no remaining reason when the last reason clears (strip the tag;
write `[unblocked::]` when freshness.md §5 says to). Removing a link
from an unblocked `^prj` leaves untagged residents and their own
reasons alone. Ctrl+D on the Depends on row deletes the line and the
field.

After planning an edit to N's `^prj` through Depends on, the Task
Card runs the subtree pass: when N is blocked before or after the
gesture (own reasons, or N's `^prj` carrying the tag), it walks N's
descendants top-down — `blockedAfter(K)` is K's own reasons or its
parent's blocked-after state — and per descendant `^prj` writes the
tag ⇔ inherited, `[?]` while blocked (a tagged `[?]` `^prj` with no
remaining reason recovers to its derived rank), and per resident the
tag ⇔ blocked, `[?]` while blocked (tagged residents with no own
reason recover with `[unblocked::]` per freshness.md §5); live Task
Links of newly Blocked tasks under today's open Pomodoros are
consumed, and commitment transfers the strongest newly-blocked lane
(never onto a `^prj` target). Write order is N's note, then each
descendant note preimage-checked (a stale note is skipped and
reported), then the daily Pomodoro cleanup. A gesture on a tagged N's
`^prj` never recovers anything: it only re-asserts the descendants'
tags. Ctrl+Z undoes N's edit only; the next reconcile re-derives the
descendants.

Schedule on `^prj` writes the inline `[scheduled::]` field and runs
the same subtree pass for a future date, a due date, and a delete; a
tagged `^prj` keeps its tag through every Schedule write. Conversion
is line ↔ line both ways. Capture `&` on `^prj` writes the line.
`Alt+]` / `Alt+[` on a `[?]` `^prj` retires its own future date; when that
leaves the project with no remaining reason, the same gesture strips
`#prj_is_blocked` from every open resident and recovers those whose only
reason was the project, writing `[unblocked::]` when freshness.md §5 says
to. A remaining reason is a future inline date or a Depends-On id that
resolves to an open task; a missing id never blocks (DC7). Cycling `^prj`
out of `[?]` to any non-Blocked status — including Alt+[ to Cancelled,
which leaves the note no longer `project(T)` — recovers the same way, and
a transcluded `^prj` recovers residents in its source note. Closed lines
are never edited.

`create-project-note-from-task` (Ctrl+Alt+Shift+N) keeps the source's
Depends-On line as the first child of `^prj` and its inline date on `^prj`
on the way forward (rebase `[[#^a]]` → `[[source#^a]]`; never seed that line
as a Tasks row; skip the legacy Sub-projects child). The new
project lands blocked only for a carried open prerequisite or a future
inline date — a `[?]` source alone seeds Ready. Commitment transfers
the residents' pre-seed lanes. On reverse, the line becomes the
restored task's first child and the date stays inline on the
root task (links re-formed relative to the destination). `[?]` sources are
accepted. Residents blocked by the project are tagged or recovered through the
shared recovery gate; entering a blocked project consumes their live Pomodoro
links in today's open entries. Reversal writes the parent first, planning
`#^prj` rewrites and today's Pomodoro cleanup against both the project's
`^prj` link and the restored block id in memory before any write. A
rewrite that throws or finds changed content after the parent write keeps
the project note and is reported (`... was kept`, with the Pomodoro
suffix when the daily rewrite failed).

Ctrl+Shift+M into a blocked project sets the moved open tasks `[?]`,
tags them `#prj_is_blocked`, promotes only open tasks' Depends-On
targets (each to that task's own lane; the destination `^prj`'s
prerequisites to the strongest moved lane), walking through a `^prj`
target to its open prerequisites without raising it, and removes their
live links from today's open Pomodoros in the same move write; moving
them out strips the tag and recovers those without own reasons, writing
`[unblocked::]` when required by the freshness gate. Move, inbox-route,
and reversal notices report the blocked and recovered counts
(`· N Blocked · M Ready again`).

Capture `&` aimed at `^prj` writes the Depends-On line. Capture of a
new task into a blocked project lands `[?]`, `#prj_is_blocked`, and
unlinked. `@route:id %s<N>` with N ≥ 1 creates the task unlinked.

Writers other than the Task Card never cascade: capture `&` on
`^prj`, close recovery, Alt+`]`/Alt+`[` on a `[?]` `^prj`,
Ctrl+Shift+M, conversion, and new child projects (capture `+`,
Ctrl+Shift+Alt+N). Each one still respects the tag proxy, so it never
contradicts the cascade, and descendants catch up at the next
reconcile. Closes and Alt+`]`/Alt+`[` that unblock a project do not
recover its sub-projects at once: descendants keep their tags until
reconcile re-derives them.

### 13.11 Rollout

An old `bob projects sync` on the MacBook cron (`:05/:20/:35/:50`)
**deletes** inline `^prj` dates. So:

1. bob-cli on the MacBook first;
2. then this host;
3. then plugins on the MacBook.

Obsidian does not run on this host, so plugin phases deploy here as
usual. Phases never run a live `bob task reconcile` or a live
`bob projects sync`. Dry runs are always fine.

### 13.12 PDR — reconcile vectors

Each vector names the rule under test. `^prj` uses plain R1–R10.

| # | rule | situation | outcome |
| --- | --- | --- | --- |
| PDR4 | R1 | well-formed Depends-On line on open `^prj`, two resolved open targets | `[dependsOn::]` set to both ids in line order; targets stamped; same as DR1 |
| PDR7 | internal | `^prj` Depends-On link to a task in its own note | kept on the line; not projected into `[dependsOn::]`; warn `project_internal_dependency` |
| PDR11 | internal | `^prj` Depends-On link to a task in its own idea note | same as PDR7; the warning says the task is in the project's own idea note |
| PDR8 | R7 | inherited cycle via a resident → `^prj` edge | keep; warn `dependency_cycle` with the path |
| PDR9 | scope | closed (`[x]`) `^prj` with a stale Depends-On line | untouched (DR18) |
| PDR10 | idempotence | second run over a reconciled vault | zero changes (except the daily-note exception in §13.5) |

### 13.13 PDB — blocking vectors

| # | situation | outcome |
| --- | --- | --- |
| PDB1 | `^prj` has one open Depends-On target; note holds a `#ref` task, a nested `#task`, and a fenced `#task` example | `#ref` and nested residents `[?]` with `#prj_is_blocked`; fenced line unchanged |
| PDB2 | same project | `^prj` is `[?]` with `local_dependency` only (never `project_dependency`) |
| PDB3 | last open target closes; a resident still has its own future `scheduled` | that resident stays `[?]` (own reason); others recover to derived rank; `#prj_is_blocked` stripped from all |
| PDB4 | `status: done` project with a still-open `^prj` prerequisite | not `project(T)`; residents are not inherited-Blocked; tag stripped |
| PDB4 | `status: canceled` project with a still-open `^prj` prerequisite | same as Done; a pending cascade (`^prj` already `[-]`, `status:` not yet `canceled`) holds those residents instead — see PDT4 Canceled |
| PDB5 | child project `parent: "[[blocked-parent]]"`; child has no own project reasons | child `^prj` and residents inherit: Blocked and tagged; see PDS1 |
| PDB6 | two open `^prj` lines in one note | not `project(T)` |
| PDB7 | `^prj` `[scheduled::]` strictly later than today; no open Depends-On target | `^prj` `[?]` with `local_schedule`; residents `[?]` with `project_schedule` and `#prj_is_blocked` |
| PDB8 | canonical daily note typed `project` with a `^prj` Depends-On line | ignored; not `project(T)` |
| PDB9 | ADJ-11: a dependent's open prerequisite is another project's `^prj`, which itself depends on an ordinary task | the `^prj` target is never raised into a lane; the walk continues and raises that project's open Depends-On targets; residents of the depended-on project are not promoted |
| PDB10 | `^prj` is blocked and its [idea note](idea-notes.md) holds open tasks | those tasks are `[?]` with `#prj_is_blocked`, and their `project_*` reason names the owner; `&` on `^prj` counts them in `blocked_residents` and consumes their links |

### 13.14 PDL — ledger vectors

Only today's open Pomodoros. `promoted[]` is the consumption seed.

| # | situation | outcome |
| --- | --- | --- |
| PDL1 | live link to a Blocked task under an open entry that has other children | link consumed; prerequisites promoted; entry kept (`consumed_blocked_references`) |
| PDL2 | that consumed link was the entry's last child | entry deleted (empty-Pomodoro rule; a running timed entry may go) |
| PDL3 | the target's last reason clears in the same run | link kept (final-state test) |
| PDL4 | closed entries in the same day file | byte-identical |
| PDL5 | struck link under an open entry | untouched |
| PDL6 | prose bullet whose only Task Link token is the Blocked target | token removed; the rest of the bullet kept |
| PDL7 | plugin: planned link-only bullet with authored child notes | same as PDL8; whole-subtree removal is retired |
| PDL8 | capture, reconcile, or plugin: planned link-only bullet with authored child notes | bullet becomes the task's clean display text; children and entry kept (`notes_kept`) |
| PDL9 | capture, reconcile, or plugin: an entry had children before this pass and none after | that entry is deleted (including a running timed entry); already-childless placeholders stay |
| PDL10 | capture, reconcile, or plugin: ledger links use alias, basename, path, case, or `[[#^local]]` spellings of the same Blocked target | every spelling consumed by resolved identity |
| PDL11 | capture: any consumed link and any entry this capture emptied | `consumed_links[]` row (`removed` / `token_removed` / `notes_kept`); deleted entry in `pomodoro_blocks` with `removed: true` |
| PDL12 | `task_complete` retires links from an entry and an unrelated placeholder is already childless | completion removes only the entry it emptied; the placeholder stays |
| PDL13 | any cleanup sees an empty closed entry with a recorded span, `[t::]`, or `[off::]` | retain the closed row and its recorded time |
| PDL14 | reconcile consumes aliased links, keeps nested notes, and removes an emptied entry beside a childless placeholder | second reconcile consumes or removes nothing; bytes stay unchanged |

### 13.15 PDG — gesture vectors

| # | gesture | outcome |
| --- | --- | --- |
| PDG1 | plugin link gesture (Ctrl+Shift+Enter or `^^`) on a dependency-blocked target, or capture when §13.5.1 refuses a drop | not linked; open prerequisites (own plus inherited) promoted; reported |
| PDG2 | same link intent through `!`, Pomodoro-link insertion, Ensure Next, or link-then-close; only the target's own future `scheduled` blocks it | pulled forward as today and linked |
| PDG3 | same toggle; only a project schedule blocks a resident | refused; project date reported; not linked |
| PDG4 | `@route:id %s<N>` with N ≥ 1 | created unlinked |
| PDG5 | new task captured into a blocked project | `[?]`, `#prj_is_blocked`, unlinked, `not_linked` with the project reasons |
| PDG6 | link toggle on a `^prj` whose only reason is its own future `scheduled` | refused; "move the project date from the `^prj` Schedule action"; never a pull-forward |
| PDG7 | capture `&` on `^prj` adding an open target | residents `[?]` + `#prj_is_blocked`; their live links consumed; commitment transferred onto the open prerequisite (never onto a `^prj` target) |
| PDG8 | Task Card Depends on adds an open target to an unblocked, untagged N's `^prj`. N has child K (2 residents) and grandchild G | N's residents, plus K's and G's `^prj` and residents, become `[?]` + tag. Their live links in today's open Pomodoros are consumed. The target rises to the strongest of their lanes. Notice `· 2 sub-projects Blocked` |
| PDG9 | removing N's last open target (N untagged, `^prj` `[?]` before) | K and G recover: tags stripped, and tagged lines with no own reason return to their derived rank with `[unblocked::]` per §5. Notice `· 2 sub-projects Ready again` |
| PDG10 | as PDG9, but K's `^prj` has its own open target | K's `^prj` loses the tag and stays `[?]` (`local_dependency`). K's residents keep `[?]` + tag (reason names K). G keeps its tags (reasons name K) |
| PDG11 | any Depends on gesture on a tagged N's `^prj` (N inherits from M) | nothing recovers. Descendants' tags are only re-asserted |
| PDG12 | Task Card Schedule writes a future date on an unblocked N's `^prj`; then a due date, or Ctrl+D on the date | like PDG8 (with `project_schedule`); then like PDG9. A tagged `^prj` keeps its tag through every Schedule write |
| PDG13 | Depends on stage on N's `^prj`, or capture `&` on it, targeting a task in a descendant | refused: "inside a sub-project of this project" |
| PDG14 | a descendant note changed after the pass read it | that note is skipped and N's write stands. Notice suffix `· 1 sub-project not updated`. The next reconcile repairs it |
| PDG15 | a link gesture (capture link guard, `^^` / Ctrl+Shift+Enter in block-id-prompt, Pomodoro link insertion) on K's `^prj` or a K resident while K's `^prj` is tagged | not linked. The `project` reason names the owning ancestor (capture) or `parent(K)` (plugins). Capture promotes the open prerequisites of each ancestor up to and including the first untagged one |
| PDG16 | a new task captured into K while K's `^prj` is tagged | lands `[?]`, `#prj_is_blocked`, unlinked, `not_linked` with the project reason |
| PDG17 | Alt+] / Alt+[ on K's tagged `[?]` `^prj` | refused, as for a tagged resident: `Project blocked by parent project · <parent(K)>` |
| PDG18 | capture `@route:id` (also `^route:id`, `#name`, `=<X>`) on a target whose only reason is `local_dependency` | open prerequisite links dropped from the line and field; `[?]` → `[*]`; linked (and started for `=<X>`); `dropped_dependencies` listed; prerequisite notes byte-identical |
| PDG19 | the same target through `@route+id!`, `@route+id` / `@route+id#type` Ensure Next, and `@route:id=x…` | dropped, then linked, relocated, or linked-and-closed exactly like an unblocked target (`x1` leaves it `[/]`, `x!1` completes it) |
| PDG20 | the dropped links were the line's only links | line deleted; `[dependsOn::]` removed |
| PDG21 | own open prerequisites plus a single own future `scheduled` | both retired in one write (PDG2 pull-forward plus the drop); linked |
| PDG22 | the line also holds a Done prerequisite and an unresolved link | the Done and unresolved links are kept verbatim in order; their field ids are kept |
| PDG23 | own open prerequisites, and the task is a resident of a blocked project (own or inherited reason) | nothing dropped; PDG1/PDG15 consumption; `drop_refused: project_blocked` |
| PDG24 | a `^prj` target with an open prerequisite | nothing dropped; PDG1 consumption; `drop_refused: project_task` |
| PDG25 | two managed Depends-On lines, or several `scheduled` fields | nothing dropped; consumption; `drop_refused: dependency_line` or `schedule` |
| PDG26 | `^route:id=` while a timed Pomodoro runs, or a later item in the batch fails | the batch fails; nothing is dropped; the dry run reports the same failure |
| PDG27 | plugin Ctrl+Shift+Enter or `^^` on a dependency-blocked target | unchanged PDG1; plugins never drop |
| PDG28 | Space then `b` or Ctrl+Shift+B Depends on add (single, marked, counted, or Task Link mode) of an open target to an ordinary task that has a live link in today's open Pomodoro | the task is `[?]`; its live links are removed and an emptied open entry is deleted; closed entries are untouched; commitment is transferred; the notice gets `· removed N Pomodoro link(s)` |
| PDG29 | the same add when the dependent lives in today's daily note; or a stale daily note after the snapshot | same-file: those effects land in one undo group. Stale daily: the dependent write stands, the notice adds `; Pomodoro links not removed`, and reconcile repairs it |

### 13.16 PDC — close vectors

Outcomes of the successor-offer rule (§12.2) once project reasons exist.

| # | situation | outcome |
| --- | --- | --- |
| PDC1 | dependent D lives in a still-blocked project; this close removed D's last *own* prerequisite | D stays `[?]`; `still_blocked{reason: project}`; no offer |
| PDC2 | this close fully unblocks a `^prj`; residents have no own remaining reason | `^prj` is the project group header (not a choice) while N has open work; every open resident (`[?]` or `[ ]`) is offered under the `project` group, or muted/folded; `#prj_is_blocked` stripped; unpicked recover to derived rank and receive `[unblocked::]` when freshness.md §5's WRITE rule applies (SO1) |
| PDC3 | same as PDC2, but one resident still has an open prerequisite of its own | that resident stays `[?]`; muted unselectable row with its reason; `#prj_is_blocked` is still stripped |
| PDC4 | dependent D is a resident of K (K's `^prj` tagged); this close removes D's last own prerequisite | D stays `[?]`; `still_blocked{reason: project, project: parent(K)}`; no offer |
| PDC5 | K's tagged `^prj` loses its last own prerequisite | stays `[?]`; `still_blocked{reason: project}`; no `project_task` recover; no PDC2 / PDC3 for K's residents |
| PDC6 | a close fully unblocks an untagged N that has tagged descendants | descendants keep their tags until the next reconcile, which recovers them (PDS4 / PDS5 outcomes). PDC2 covers only N's own residents |
| PDC7 | PDC2 or PDC3, with the resident in the project's idea note | same result; the row's `note_path` is the idea note and its offer names the owner as `project` |

### 13.17 PDF — Databricks fixtures

Use these two vault states as end-to-end fixtures. Adapt descriptions
if the notes have been edited since. The Depends-On child stays; there
is no R0 hoist.

**PDF1 — pre-06:57 (links still in the ledger).**
`job_apply_to_databricks.md` has a Depends-On child
`[[job#^update-linkedin]]` on a `[?]` `^prj` with
`[dependsOn:: job__update-linkedin]`, and two `#ref` tasks `[*]`
under `### Next & In Progress`. Both `#ref` Task Links sit in the
open timed `0645-0710 — JOB` Pomodoro, which has other children.

After one reconcile:

- the Depends-On child stays;
- `[dependsOn:: job__update-linkedin]` remains on a `[?]` `^prj`;
- both `#ref` tasks are `[?]` with `#prj_is_blocked` (PDB1);
- exactly those two links are consumed (PDL1); the JOB entry is kept
  because other children remain;
- LinkedIn (the prerequisite) is promoted;
- a second run changes nothing (PDR10).

A sibling fixture of PDF1 whose blocked links are the last children of
their entry expects that entry deleted (PDL2).

**PDF2 — current (links already removed by hand).** Same project note
and field, no live `#ref` links under today's open Pomodoros.

After one reconcile: the inherited Blocked and tags of PDF1, and
**no** ledger change (`consumed_blocked_references` empty for those
two tasks). `job.md`'s LinkedIn task stays `[?]` from its own
dependency. `job_update_cv`'s `^prj` is not raised (PDB9).

### 13.18 PDT — `#prj_is_blocked` tag vectors

`tag_scope = every_resident`: every open resident of a blocked
project carries the tag.

| # | situation | outcome |
| --- | --- | --- |
| PDT1 | project becomes blocked (open projected prereq or future `^prj` scheduled); note holds open residents | each open resident gains exactly one `#prj_is_blocked`; `^prj` does not |
| PDT2 | project recovers (last reason gone) | tag stripped from every open resident |
| PDT3 | resident moved out of a blocked project | tag stripped from the moved task |
| PDT4 | project becomes `status: done` | tag stripped from every open resident |
| PDT4 | `^prj` is canceled while `status:` is not yet `canceled` (pending cascade) | open residents of that project and of projects that inherit through it stay frozen: no status transition, no tag strip, no `[unblocked::]` until sync cascades |
| PDT5 | hand-copied `#prj_is_blocked` on an open task that is not a resident of a blocked project | stripped |
| PDT6 | `#prj_is_blocked` on an open `^prj` that inherits no reason | never added; if present, stripped |
| PDT7 | closed (`[x]` / `[-]`) line carrying `#prj_is_blocked` | untouched (history) |
| PDT8 | resident already tagged, project still blocked | exactly one tag (no duplicate) |
| PDT9 | placement | tag lands after the fields and `#hide`, before `^id` (`task_metadata_insertion_offset`) |
| PDT10 | CRLF preserved | tag edit uses the note's line endings |
| PDT11 | resident with its own open prerequisite, in a blocked project | still tagged `#prj_is_blocked` (and stays `[?]` for both reasons) |
| PDT12 | token-bounded matching | `#prj_is_blocked` is never matched as `#prj`; `#prj` is never matched as `#prj_is_blocked` |
| PDT13 | an open `^prj` that inherits a reason | tagged exactly once; placement as PDT9 |

### 13.19 PDS — sub-project cascade

Outcomes of the cascade rule (§13.3) in reconcile. Reconcile resolves
`parent:` for every recognised project from the scan it already holds,
so the cascade costs no extra file reads.

| # | Situation | Outcome |
| --- | --- | --- |
| PDS1 | N's `^prj` has one open target X. Child K (`parent: "[[N]]"`) has no own reason; its residents are a nested `#task` and a `#ref` task | K's `^prj` → `[?]` + `#prj_is_blocked`, with reason `project_dependency{project: N, open_ids: [X]}`. Both residents → `[?]` + tag, with the same reason. N's `^prj` stays untagged |
| PDS2 | grandchild G of K (3 levels) | G's `^prj` and residents are Blocked and tagged; their reasons name N |
| PDS3 | N's `^prj` has a future inline date and no open target | descendants get `project_schedule{project: N, date}` |
| PDS4 | X closes | K and G lose every tag. Each line returns to its derived rank. `[unblocked::]` is written per freshness.md §5 (a `#hide` `^prj` is skipped) |
| PDS5 | as PDS4, but K's `^prj` also has its own open target Y | K's `^prj` loses the tag but stays `[?]` (`local_dependency`). K's residents keep `[?]` + tag (reason names K). G keeps its tags (reasons name K) |
| PDS6 | K's parent is an area note, a terminal project, a two-`^prj` note, a canonical daily note, unresolvable, an ambiguous basename, a list-form `parent:`, or K itself | no inheritance. A hand-copied tag on K's `^prj` is stripped |
| PDS7 | N → K → G with K `status: done` | G inherits nothing from N (the chain stops at the first non-project) |
| PDS8 | N's `^prj` Depends-On line links a task in K or G | the link is kept on the line, never projected into `[dependsOn::]`, and warns `project_internal_dependency`; it blocks nobody |
| PDS9 | parent cycle A ↔ B; A's `^prj` has an open target | B inherits from A; A gets no reason from itself; `project_parent_cycle` warns once, naming both |
| PDS10 | live Task Links to K's `^prj` and to a K resident under today's open Pomodoro | both are consumed. X is promoted through the ancestor edges (ADJ-11 still never raises a `^prj` target). `consumed_blocked_references` lists the reasons |
| PDS11 | Y depends on a K resident while N's `^prj` depends on Y | R7 warns `dependency_cycle` through the implicit ancestor edge |
| PDS12 | second run over a reconciled tree | zero changes |
| PDS13 | K's `^prj` was `[*]` and linked today when N became blocked | `[?]`; the link is consumed; the lane is lost |
| PDS14 | `bob projects sync --dry-run` on a cascade-blocked tree | tags cause no catalog change: descriptions omit the tag, catalog row states stay unchanged, and a `[?]` child remains open |
| PDS15 | `parent: "[[N\|Alias]]"`, `"[[dir/N]]"`, `"[[N#Heading]]"` | all resolve to N |

## 14. Blocks lines

Every open task that other open tasks depend on carries one
machine-owned `🧱 **BLOCKS:**` child listing those dependents. The line
is a projection of Depends-On: `bob task reconcile` is the authority,
every forward-edge writer keeps it current, a closed owner's line
freezes as history, and nothing reads it back as dependency input.

```markdown
- [?] #task Did enrolling for unemployment work! [id:: cash__unemployment] [scheduled::
  2026-10-14] ^unemployment
  - 🧱 **BLOCKS:** [[#^audit-subscriptions]] • [[#^call-north-face]] •
    [[#^get-access-money]] • [[#^save-verizon-router-pwd]]
  - Kelly just needs 2 pay stubs and/or my W2!
```

A chain node reads upstream, then downstream:

```markdown
- [?] #task Make appt w/ Rahway Hospital for CT scan! ^rahway
  - ⛓️ **DEPENDS ON:** [[#^hospital-swarm]]
  - 🧱 **BLOCKS:** [[#^appt-7d-after]]
  - 🗓️ **SCHEDULE LOG**
```

In Obsidian the line renders as chips from the same family as the
Depends-On chips. A 🔑 marks each dependent for which this task is the
last thing in the way:

```text
[?] Did enrolling for unemployment work!
    🧱 blocks  ( ? Audit monthly subscriptions 🔑 )  ( ? Dispute North Face… 🔑 )  ( ? Get access… 🔑 )  ( ? Save Verizon… 🔑 )   frees 4
[ ] The first SASE launch post: introduction
    🧱 blocks  ( ? Review outline and intro proposal )                                       frees 0 of 1
[x] (a closed prerequisite: the frozen line)
    🧱 was blocking  ( ✓ … )  ( ? … )                                                         ✓ freed 2
```

### 14.1 Vocabulary

- **Blocks line:** the single managed child `🧱 **BLOCKS:**` that lists
  the owner's open direct dependents as plain Task Links.
- **Owner:** the prerequisite task that carries the line.
- **Frozen line:** a Blocks line on a closed owner. Reconcile and
  writers never touch it.

`⛓️ **DEPENDS ON:**` on the dependent remains the only place a
dependency is stored; it is edited from the dependent's Depends on
stage or from the owner's Blocks stage (§15), which writes the same
line. No engine reads a Blocks line as dependency
input: not Blocked derivation, promotion, consumption, successor
offers, or fields. A hand edit of a Blocks line never adds or removes
an edge; reconcile restores the canonical line.

**Key invariant (BR26, BR27):** deleting every BLOCKS line in the vault
changes nothing about blocking, promotion, scheduling, successor
offers, fields, or authored edges. The next reconcile rebuilds
identical bytes, and a second run makes zero changes.

### 14.2 Grammar

```text
<indent>- 🧱 **BLOCKS:** <link> • <link> • …
```

- **Writer form.** `🧱` (U+1F9F1, one code point, no VS16), one space,
  `**BLOCKS:**`, one space, then links joined by `•` (U+2022 with one
  space on each side).
  - No aliases, embeds, strikes, or duplicate entries.
  - The line is deleted when it would be empty; there is no
    placeholder.
- **Link form.** Same as §3: the shortest unambiguous form from the
  owner's note (`canonical_link` / nav `canonicalDependencyLink`), so
  `[[#^id]]`, then `[[basename#^id]]`, then `[[dir/note#^id]]`.
- **Reader tolerance.** All of these canonicalise:
  - the emoji is missing, or is `🚧`, `⛓️`, or `⛓`;
  - the label is `BLOCKING`;
  - the separator is `·`, `,`, or whitespace;
  - a link is aliased, struck, or embedded;
  - the order is not canonical;
  - an entry is duplicated;
  - the line is a direct child in any slot.
- **Not a line:**
  - a lowercase label;
  - the label `BLOCKED BY` (it names the opposite direction);
  - a fenced, nested, blockquoted, or marker-less line.
- **Parse algorithm.** Use the §2.3 algorithm, keyed on its own label:
  link scanner first, never split on separators, and only a direct
  child of a `#task` counts. The Depends-On and BLOCKS parsers each
  return not-a-line for the other's line (BK20).
- **Malformed** means prose after the links, a half-typed link, a bare
  note link, a heading link, or separators only. A malformed line is
  left alone and warns `malformed_blocks_line`. Writers insert no
  second line beside it.

### 14.3 Membership

```text
open(t)    = status type Todo | In Progress | On Hold (includes [?])            (§4.1)
edges      = the accepted explicit edges R1–R10 project: resolved scanned-task targets
             of the managed line. Excluded: R4 unresolved, R5 non-task, R6 self, archive
             (done/) targets, previous-daily or unencodable targets kept verbatim, and
             ^prj internal or descendant targets. Implicit resident → ^prj edges and
             transitive chains are never edges here.
blocks(T)  = { D : (D → T) ∈ edges ∧ open(D) ∧ D not in the previous daily note }
T owns a line ⇔ open(T) ∧ blocks(T) ≠ ∅ ∧ T is writable (not the previous daily note)
closed T   → its line is never touched: frozen history
```

- A `^prj` dependent is listed once, as its own `^prj` line. Its
  residents are never listed.
- A cycle A ↔ B lists each task on the other's line. R7 already warns
  about the cycle.
- `#hide`, `ref/`, inbox, and today's daily-note tasks are in scope on
  both sides.

### 14.4 Identity and minting

- A dependent with no `^block-id` gets one appended, minted with
  `mint_block_id(description, used)`. This is the SB pipeline of
  §11.7: the body after the status box, cleaned with the `#task`
  global filter. `used` is every block id in the dependent's note plus
  this gesture's or run's reservations.
- **Interactive nav gestures ask first.** When a Depends-On or Blocks
  gesture would append that mint to an existing task, nav shows the
  New block ID stage pre-filled with the SB mint. ↵ writes the chosen
  id in the same transaction the mint used; Esc, q, and Ctrl+[ cancel
  the whole gesture with nothing written. Target `＋ id` prompts still
  come first. Reconcile, capture, hand-edit mirrors, conversion,
  promotion, and any other path with no interactive gesture still mint
  silently.
- The mint happens once per dependent. Existing ids stay stable.
- Minting never adds `[id::]`, because `[id::]` means "is a
  prerequisite".
- BLOCKS writes never stamp `[fresh::]`, never change a status, lane,
  tag, or field, and never touch the owner's task line. They write
  only the child line, plus the dependent's minted `^id`.
- **Never emit a link to an id that will not exist on disk after the
  write.**
  - nav mints inside the dependent's own transaction, before any
    cross-note follow-up.
  - capture mints inside its atomic staged batch.
  - Reconcile skips listing a dependent whose mint lands in a note
    that the quiet interval will defer this run (same predicate as the
    guarded write). The next run lists it.
- Dry-run and Escape mint nothing.

### 14.5 Order and position

- **Order.** Sort entries by canonical link text after ASCII
  case-folding, comparing by Unicode code point. Raw code-point order
  breaks ties.
  - Same-note `[[#^…]]` entries therefore come first, then cross-note
    entries grouped by note.
  - JS must compare code points, never UTF-16 units, so nav, ledger,
    and Rust emit identical bytes (BK21, BW17).
  - Because the order is a projection, it is independent of document
    order, which reconcile regroups every run.
- **Position.** Insert after the Depends-On subtree when there is one.
  Otherwise use the Depends-On slot: the first direct child, or the
  second after a first-child `❌ **CANCEL LOG**`.

  ```text
  - [ ] #task T ^t
    - ❌ **CANCEL LOG**        (if present; stays first)
    - ⛓️ **DEPENDS ON:** …     upstream: what T waits on
    - 🧱 **BLOCKS:** …         downstream: what waits on T
    - 🧱 **MOVED:** …          closing-label hand-off record (§14.17)
    - user children, 🗓️ SCHEDULE LOG, Work Log …
  ```

  - Reuse the task's existing child indent; otherwise use the parent
    indent plus one tab.
  - Preserve CRLF and the final-newline state.
  - **Never move an existing BLOCKS line.** Rewrite it in place and
    delete duplicates after the first.
  - A task that later gains a Depends-On line gets it in the first
    slot, so the order still reads upstream, then downstream.

- **`bob projects sync`.** The Projects catalog is a separate host
  section. Sync retires legacy Sub-projects rows there and writes no
  marker child (MC8).

### 14.6 Reconciliation

Reconcile is the authority. Gestures are early courtesy writes, and
closes, vim edits, agent edits, and moves are repaired only by
reconcile.

1. **Export the edge set.** `ReconcileWorker` records each open
   dependent's accepted explicit targets (§14.3) in
   `ReconcileOutcome`.
   - Record at the same points as `record_graph`, but before its
     block-id early return, so id-less dependents are included.
   - Record before `add_resident_implicit_edges`.
   - Also record the dependents whose Depends-On line is malformed
     (R10), as the uncertain set.
   - Key dependents by `(file_index, task_index)`. Reconcile never
     adds or removes task lines, so those keys survive its edits;
     debug-assert this after the re-parse.
2. **New pass `reconcile_blocks_lines`.** It runs right after the
   R1–R10 re-parse loop and before `task_blocks` / `dependency_edges`,
   over the re-parsed text. It is a separate pass, so a task that
   gains an R2 Depends-On line and a BLOCKS line in one run cannot
   have two inserts at one index flip their order.
3. **Owners to check.** These are every T in `blocks(T)`, plus every
   open, writable task that already has a BLOCKS child. To find the
   latter, byte-prefilter notes for `BLOCKS` / `BLOCKING`. Never walk
   every task's children.
4. **Steps for each owner.** Mint, then render against the post-mint
   state, then call the shared planner with the desired link set:

   | Existing line | Result |
   | --- | --- |
   | missing | insert |
   | different entries | rewrite in place |
   | same entries, non-canonical | canonicalise |
   | not desired | delete |
   | duplicates | keep the first, delete the rest |
   | any malformed BLOCKS child | leave every BLOCKS child of that owner alone and warn |

5. **Never prune on uncertainty.** An existing entry that resolves to
   an uncertain dependent is kept, but an uncertain dependent is never
   newly added.
6. **Guarded output.** Edits are structural, so they join the
   reconciled set: the 2 s quiet interval, preimage checks, and
   recovery snapshots apply. Originals merge into `pre_reconcile`,
   keeping the earliest copy.
7. **Preconditions.** The pass inherits today's preconditions: the
   daily note exists and has a Pomodoros section. Live gestures do not
   depend on reconcile.

### 14.7 Immediate writers

| Writer | BLOCKS behaviour |
| --- | --- |
| nav Blocks stage (Task Card ⇧B, Ctrl+Shift+Alt+B, palette, line entries, counted, marked batches) | Applies the same Depends-On, status, freshness, lane, Pomodoro, and project effects as the equivalent forward edits (§15.6). Same-note writes use one transaction; cross-note sources are prepared before dependent notes, then BLOCKS mirrors follow only committed dependents. An id-less open dependent is named first on the New block ID stage, pre-filled with the SB mint; ↵ writes that id in the same transaction; Esc cancels with nothing written. |
| nav Depends on stage (Task Card `b`, Ctrl+Shift+B, Space on the line, counted, palette, marked batches) | **Same-note targets:** the owner's BLOCKS edit and any minted dependent id go into the dependent's one transaction, so one Ctrl+Z undoes both. **Cross-note targets:** after the commit, a best-effort follow-up per target note, for old ∪ new targets. It uses the open editor (its own undo entry), otherwise a preimage-checked `vault.process`. On failure the notice gains `· 🧱 BLOCKS not updated`; nothing rolls back. Preparation never writes a reverse entry. Target `＋ id` prompts still come first; then an id-less dependent is named on the New block ID stage, pre-filled with the SB mint. Esc at that prompt cancels the whole gesture. |
| nav removals (chip ×, api v3 `removeDependency`, Ctrl+D on the Depends on row, counted Ctrl+D) | Remove the dependent from each removed target's line, deleting the line when it empties. |
| nav hand-edit mirror (cursor leaves an edited Depends-On line; undo re-arms it) | Diff the burst baseline's targets against the final targets and mirror the difference. Clearing the whole line removes every old target. This keeps cross-note undo honest. |
| capture `&` (and Bob Mac Capture through bob) | Stage each added target's BLOCKS entry and the dependent's minted `^id` in the same batch, using the shared Rust planner. The target's block is reported as a `dependency_target` task block. |
| capture `*` (and Bob Mac Capture through bob) | Stage N's BLOCKS entry on T in the same batch when T gains N as a prerequisite. N is reported as a `dependency_target` task block; T is reported as a `dependency` task block. A minted N id is `minted_blocker_block_id`, not `minted_dependent_block_id`. |
| capture dependency drop (§13.5.1) | Stage the dependent's removal from each dropped prerequisite's line. Prerequisite task lines are still never edited. |
| Ctrl+Shift+M move, `bob task move`, `bob task archive`, project conversion | The moved owner's line moves with it; generic link rebasing applies. `bob task move` repairs the moved owner's dependency identity and inbound references, then leaves BLOCKS/status reconciliation explicit. Conversion never copies a BLOCKS line as a user child. Links into a moved or converted dependent are left to reconcile. |
| Closes, cancels, reopens (capture `x` / `!`, Ctrl+Enter, Alt+], Mac Capture, hand edits) | **None.** The owner's line freezes; a closed dependent drops off at the next reconcile. Chips hide the lag. |
| Moving closing labels (capture `~` / `~~`, `bob task relate`, nav delegation) | Write one frozen `🧱 **MOVED:**` line per target on S once ([§14.17](#1417-moved-lines)). Nothing else writes MOVED. Reconcile, merge, rename, archive, and every other writer leave it alone except to rebase its links. |

All writers share one planner, implemented as a Rust function with a
JS twin and pinned by the same vectors.

- A writer computes the desired entries and the planner turns them
  into edits:
  - reconcile computes the full projection;
  - gestures compute (existing entries resolved to identities) ∪ added
    − removed.
- Writers compare canonical output before writing, so no-ops write
  nothing and add no undo entries.
- Machine writes are annotated, so nav's listeners ignore them.

### 14.8 Gestures

| Gesture | Behaviour |
| --- | --- |
| Space on a BLOCKS line | Opens the owning task's Blocks stage directly, without the Task Card. |
| Ctrl+Shift+Alt+B on a Depends-On or BLOCKS line | Opens the owning task's Blocks stage directly, never the link under the cursor. |
| Hand edit (typing, deleting an entry, deleting the line) | Never an edge change. Once per burst, nav shows “🧱 BLOCKS is generated from DEPENDS ON lines · edit it with Ctrl+Shift+Alt+B”. Reconcile restores the line. |
| Ctrl+Shift+Enter | Refused with the same notice. |
| Ctrl+Enter on a link | Closes or reopens the linked dependent: root-only, with no strike, no re-embed, and no tree close (as §8 for Depends-On links). |
| Alt+] / Alt+[ on the line | Cycles the dependent under the cursor; never reformats the bullet. |
| Space on a Depends-On line, palette Edit task dependencies | Acts on the owning task (its Task Card or Depends on stage), never on the chip under the cursor. |

### 14.9 Chips

- **Data.** A reverse index `id → open dependents`, built from the
  in-memory Tasks memo (`dependsOn` / `id`, the same source as the
  Depends-On chips). Tasks rows whose path contains the exact
  `_conflicts` segment are removed before the memo reaches this index,
  so a copy cannot add a dependent or hide a live dependent's 🔑 badge.
  - It is shared infrastructure, so later features can reuse it:
    review cards and the close preview.
  - Chips render the **live** set in the stored line's order. A live
    dependent missing from the text is appended in canonical order and
    counted.
  - A stored entry that is no longer live renders dashed, with the
    tooltip `No longer waiting on this task · refreshes on the next reconcile`,
    and is not counted.
- **Anatomy.** Reuse the `bob-dep-row` / `bob-dep-chip` family and the
  `--task-status-*` tokens:
  - miniature checkbox, a ~40-character description, `↗ note` for
    cross-note entries, hover preview, click / Mod-click;
  - a `^prj` chip shows 🧩 and the project note name;
  - `#hide` chips are muted.

  There is no new palette. Chips never change line height and wrap
  between chips, never inside one.

- **🔑 badge.** T is D's only remaining reason to be Blocked: no other
  open prerequisite (by D's `dependsOn` ids), no future `scheduled`,
  and no `#prj_is_blocked`.
  - The tooltip lists the other reasons:
    `also waits on "Outline" · 2026-11-02 · project sase`.
  - Each badge has `aria-label` text, and colour is never the only
    signal. Every live dependent is `[?]`, so status colour cannot
    tell chips apart; the badge carries that signal.
- **Label and summary.** The summary is never written to Markdown.

  | Owner | Label | Summary |
  | --- | --- | --- |
  | open | `🧱 blocks` | `frees N` when every live chip has 🔑, else `frees N of M` |
  | closed (frozen line) | `🧱 was blocking`, muted, no badges | `✓ freed M` |

- **Editing controls (decision chips = yes).** An open owner row with
  nav api.blocks?.version >= 1 gets a trailing ＋ with aria-label “Edit what this task
  blocks”; it opens Blocks… at the row's 0-based line. Each live chip
  gets a hover × with aria-label “Stop blocking <name>”; it calls
  api.blocks.removeDependent. Dashed stale chips and frozen rows get no
  controls. Without api.blocks, rows stay navigation-only. The tooltip
  is “Generated from DEPENDS ON lines · ＋ / × edit through Blocks…
  (Ctrl+Shift+Alt+B)”. Controls do not change line height; Live Preview
  and Reading view behave the same.
- **Toggle.** `toggle-dependency-chips` toggles Depends-On and BLOCKS
  rows together.
- **Without the plugin**, the line still reads as plain links.
- **Implementation.** Write new fragments with an explicit relation
  direction. Never reuse the incoming row's `waiting on` copy, action
  callbacks, or aria labels from 140, 150, or 280.
- **Ledger echo.** The same 🔑 set drives the frees mark after Task Links in today's
  ledger ([Frees marks](frees-marks.md)).

### 14.10 Kill switch

```yaml
dependencies:
  blocks_lines: true # write 🧱 BLOCKS lines on prerequisites (docs/task-dependencies.md §14)
```

The key lives in `~/.config/bob/config.yml` (`BOB_CONFIG_FILE` /
`XDG_CONFIG_HOME` apply). Rust and nav read it.

- An invalid value falls back to `true` and warns through the existing
  paths: reconcile stderr, and a capture warning string.
- With `false`, reconcile's desired set is empty: it removes every
  BLOCKS line on open tasks, mints nothing, and leaves frozen lines
  alone. Gestures write no BLOCKS edits.

### 14.11 Outputs and warning kinds

**Reconcile JSON (additive).** These use the same line convention as
`adopted_dependency_lines`:

- `blocks_line_updates`: `{path, line, task, kind, added[], removed[]}`,
  where `kind` is one of `inserted`, `rewritten`, `canonicalized`,
  `removed`, or `deduplicated`;
- `minted_dependent_block_ids`: `{path, line, block_id}`;
- the new warning kind `malformed_blocks_line` in
  `dependency_warnings`.

Human output gets a `🧱` group in the existing dependency style.
`--dry-run` previews all of it.

**Capture JSON (additive, omitted when empty).** Each item gets
`blocks_line_updates` rows of the same shape, and
`minted_dependent_block_id`. Human output stays quiet when the mirror
works.

No new subcommand, flag, or Tasks field.
`bob query --tasks "(not done) AND (is blocking)"` already answers
read-only questions.

### 14.12 Rollout

- **Guards and chips ship before any writer emits lines.** That is why
  `cli-reconcile` depends on `plugin-guards` and `chips`.
- **Reconcile is the first vault-wide writer.** Gestures are courtesy
  writes on top of it.
- **Kill switch.** `dependencies.blocks_lines: false` removes every
  BLOCKS line on an open task losslessly; frozen lines stay.
- **The MacBook.** Its cron is the only hooks runner. Until it is
  updated, live Obsidian gestures still write courtesy lines, and the
  next reconcile on an updated bob repairs the rest. Plugin guards
  must land before writers so an old recogniser never treats a BLOCKS
  line as a Task Link.
- **Phase 2.** Editing from the prerequisite is the Blocks stage and
  its BLOCKS chip controls (§15).

### 14.13 BK — parse vectors

`line` is the candidate BLOCKS line on its own; `context` names what
surrounds it. `verdict` is one of `accept(n)` (a line with n entries),
`empty` (label but no links), `malformed`, or `not-a-line`.
`canonical` also requires sorted, duplicate-free writer-form entries.

| # | line | context | verdict |
| --- | --- | --- | --- |
| BK1 | `🧱 **BLOCKS:** [[#^a]]` | direct child of a `#task` | accept(1), canonical |
| BK2 | `🧱 **BLOCKS:** [[#^a]] • [[cash#^b]] • [[money/cash#^c]]` | direct child | accept(3), canonical |
| BK3 | `🧱 **BLOCKS:** [[#^a\\|b • c]]` | alias contains `•` | accept(1), canonicalise |
| BK4 | `**BLOCKS:** [[#^a]]` | emoji missing | accept(1), canonicalise |
| BK5 | `🚧 **BLOCKS:** [[#^a]]` | WIP emoji | accept(1), canonicalise |
| BK6 | `⛓️ **BLOCKS:** [[#^a]]` and `⛓ **BLOCKS:** [[#^a]]` | chain emoji | accept(1), canonicalise |
| BK7 | `🧱 **BLOCKING:** [[#^a]]` | legacy label | accept(1), canonicalise |
| BK8 | `🧱 **BLOCKS:** [[#^a]] · [[#^b]]` / `[[#^a]], [[#^b]]` / `[[#^a]] [[#^b]]` | separators | accept(2), canonicalise |
| BK9 | `🧱 **BLOCKS:** ~~[[#^a]]~~` / `![[#^a]]` | struck / embedded | accept(1), canonicalise |
| BK10 | `🧱 **BLOCKS:** [[cash#^b]] • [[#^a]]` | out of order | accept(2), canonicalise to `[[#^a]] • [[cash#^b]]` |
| BK11 | `🧱 **BLOCKS:** [[#^a]] • [[#^a]]` | duplicate entry | accept(2), canonicalise to one entry |
| BK12 | `🧱 **BLOCKS:**` | label only | empty |
| BK13 | `🧱 **BLOCKS:** [[#^a` | half-typed | malformed |
| BK14 | `🧱 **BLOCKS:** [[#^a]] until Friday` | trailing prose | malformed |
| BK15 | `🧱 **BLOCKS:** [[note]]` / `[[note#Heading]]` / `• ,` | no block id / separators only | malformed |
| BK16 | `🧱 **blocks:** [[#^a]]` | lowercase | not-a-line |
| BK17 | `🧱 **BLOCKED BY:** [[#^a]]` | inverse label | not-a-line |
| BK18 | `🧱 **BLOCKS:** [[#^a]]` | fenced / grandchild / hangs off a Work Log entry / blockquoted / no list marker | not-a-line |
| BK19 | `🧱 **BLOCKS:** [[#^a]]` | third direct child after prose | accept(1) (no slot is enforced on read) |
| BK20 | BK1 through the Depends-On parser; DP1 through the BLOCKS parser | cross-parse | not-a-line both ways |
| BK21 | entries `[[zeta#^e]]`, `[[élan#^d]]`, `[[cash#^c]]`, `[[Cash#^a]]`, `[[#^b]]` | sort | `[[#^b]] • [[Cash#^a]] • [[cash#^c]] • [[zeta#^e]] • [[élan#^d]]` |

### 14.14 BR — reconcile vectors

| # | situation | outcome |
| --- | --- | --- |
| BR1 | open D `^d` depends on open T, same note | T gains `🧱 **BLOCKS:** [[#^d]]` (`inserted`) |
| BR2 | D in `cash.md` (unique basename), T elsewhere | entry `[[cash#^d]]`; ambiguous basename → `[[money/cash#^d]]` |
| BR3 | three dependents, same-note and cross-note | one line, sorted per BK21 |
| BR4 | D has no `^block-id` | D gains ` ^<mint>` (SB); no `[id::]` and no `[fresh::]`; T lists it; a `minted_dependent_block_ids` row |
| BR5 | D's note is inside the quiet interval and D needs a mint | D not listed this run; next run mints and lists it; then zero changes |
| BR6 | T has Depends-On (with a nested child) and a Schedule Log | BLOCKS inserted right after the Depends-On subtree |
| BR7 | T has a first-child Cancel Log and no Depends-On | BLOCKS inserted second |
| BR8 | T is `^prj` with Depends-On, BLOCKS, and a legacy Sub-projects row | sync retires the row into the catalog; a later dry run changes nothing |
| BR9 | T's only listed D closes | entry dropped; line deleted (`removed`) |
| BR10 | T closed, line lists open D | untouched (frozen) |
| BR11 | T reopens | line re-projected |
| BR12 | T or D in the previous daily note | T never written; D never listed or minted |
| BR13 | hand-added entry with no forward edge | removed (`rewritten`) |
| BR14 | any BK3–BK11 variant with the right entries | `canonicalized` |
| BR15 | two BLOCKS lines under T | first rewritten, the rest deleted (`deduplicated`); copy-paste under a task with no dependents → deleted |
| BR16 | malformed BLOCKS line under T | every BLOCKS child of T untouched; warn `malformed_blocks_line`; no second line |
| BR17 | D's Depends-On line malformed (R10) | existing entries naming D on any T kept; D never newly added |
| BR18 | D's link is R4 / R5 / R6, an archive target, or a previous-daily / unencodable target kept verbatim | no entry for that link |
| BR19 | `^prj` P depends on T; P has residents | T lists `[[p#^prj]]` only |
| BR20 | `^prj` internal or descendant target | no entry |
| BR21 | R2 field-only dependency is adopted to a managed line | listed |
| BR22 | cycle A ↔ B | each lists the other |
| BR23 | `#hide`, `ref/`, inbox, and today's daily-note tasks on either side | listed normally |
| BR24 | `dependencies.blocks_lines: false` | every BLOCKS line on an open task removed; frozen lines stay; no mints |
| BR25 | invalid `dependencies.blocks_lines` | behaves as `true`; stderr warning |
| BR26 | delete every BLOCKS line in a reconciled vault | one run rebuilds identical bytes; fields, statuses, edges, promotion unchanged |
| BR27 | second run over a reconciled vault | zero changes |
| BR28 | owner's note modified < 2 s ago | edits deferred (structural) |
| BR29 | `--dry-run -f json` | identical rows; nothing written; no mints persisted |

### 14.15 BW — write vectors

| # | gesture | outcome |
| --- | --- | --- |
| BW1 | stage adds same-note T to D | D's line and T's BLOCKS change in one transaction; one Ctrl+Z restores both |
| BW2 | stage adds cross-note T | D commits; then T's note gains or updates its line (open editor, else preimage-checked `vault.process`) |
| BW3 | the cross-note follow-up finds T changed or unreadable | D's write stands; notice suffix `· 🧱 BLOCKS not updated`; no rollback |
| BW4 | D lacks `^block-id` on an interactive Depends-On or Blocks gesture | New block ID stage pre-filled with the SB mint; ↵ writes `^id` in D's own transaction, before any follow-up; no `[id::]`. Reconcile, capture, and hand-edit mirrors still mint silently. |
| BW20 | Ctrl+Shift+B (or Task Card `b`) on an id-less open D picking an ID'd open T | mint-confirm stage; subtitle names the 🧱 BLOCKS link and D's note/line; input starts selected |
| BW21 | ↵ on that pre-filled prompt | D's line, `^id`, and T's BLOCKS entry land in one transaction; one Ctrl+Z restores all of it (BW1) |
| BW22 | a typed valid unique id on the mint-confirm prompt | that id is written in place of the SB mint |
| BW23 | Esc, q, or Ctrl+[ at the mint-confirm prompt, or closing the modal | nothing written: no Depends-On edit, no target preparation, no mirror, no stamp, no lane change, no Pomodoro consumption, no inbox routing; no error notice |
| BW24 | counted or marked gesture with k id-less dependents | `ID k of n` one at a time; reservations carry across the queue so later suggestions skip chosen ids; target `＋ id` prompts still come first |
| BW5 | removal via stage, chip ×, api `removeDependency`, or Ctrl+D on the Depends on row | D's entry leaves T's line; empty line deleted |
| BW6 | add to a T that already lists D | byte-identical; no write; no undo entry |
| BW7 | T closed, or in the previous daily note | T not written |
| BW8 | T's BLOCKS line malformed | left alone; D's write stands; suffix `· 🧱 BLOCKS not updated` |
| BW9 | counted `N<Space>` add-to-all on k dependents | T's single line lists all k, sorted |
| BW10 | hand edit adds / removes a link on D's line (cursor leaves) | T lines updated from the diff |
| BW11 | Ctrl+Z of a cross-note add in D's editor | the mirror re-fires and removes D from T's line |
| BW12 | hand edit confined to a BLOCKS line | no graph change; the generated-line notice once |
| BW13 | capture `&cash:t` on a new task or an explicit dependent | T's line updated in the same staged batch; row reported; T reported as a `dependency_target` task block |
| BW14 | capture dependency drop of T1 and T2 | D removed from both lines in the same batch |
| BW15 | kill switch off | no writer writes BLOCKS or mints for it |
| BW16 | capture `--dry-run` | rows reported; nothing written |
| BW17 | the same input rendered by Rust and nav | byte-identical line (BK21 included) |
| BW18 | project conversion forward / reverse | a BLOCKS line is never copied as a user child |
| BW19 | Ctrl+Shift+M of T | T's line moves with rebased links; never two BLOCKS lines |

### 14.16 BC — chip vectors

| # | situation | render |
| --- | --- | --- |
| BC1 | open T; one open D whose only reason is T | `🧱 blocks ( ? D 🔑 ) frees 1` |
| BC2 | D also waits on open U | no 🔑; `frees 0 of 1`; tooltip `also waits on "U"` |
| BC3 | D's only other reason is a future `scheduled` | no 🔑; the tooltip names the date |
| BC4 | D carries `#prj_is_blocked` | no 🔑; the tooltip names the project |
| BC5 | four dependents, all 🔑 | `frees 4` |
| BC6 | cross-note D | `↗ note` |
| BC7 | `^prj` D | 🧩 plus the project note name |
| BC8 | stored entry no longer live (open owner) | dashed; the refresh tooltip; not counted; with no live chip left, the summary is omitted |
| BC9 | live D missing from the stored line | appended in canonical order; counted |
| BC10 | closed owner | `🧱 was blocking`, muted, no 🔑, `✓ freed M` (M = stored entries); entries show their current status and are never dashed as stale; a missing target shows `⚠ ^id not found` |
| BC11 | D carries `#hide` | muted chip |
| BC12 | interaction | click opens D, Mod-click opens a new tab, hover previews; on open owners with api.blocks, ＋ opens Blocks… and × removes a live dependent; no controls on stale/frozen rows or without the API |
| BC13 | 60-character description | cut at about 40; full text in the tooltip |
| BC14 | `toggle-dependency-chips` | toggles Depends-On and BLOCKS rows together |
| BC15 | malformed or not-a-line BLOCKS row | no chips |
| BC16 | live owner and dependent repeated in two `_conflicts/` copies | one live chip; only the live dependent contributes the 🔑 | `frees 1` |

### 14.17 Moved lines

A frozen `🧱 **MOVED:**` child records that a closing label handed
the source's open dependents to a target before the source closed.
The binding semantics live in
[task-relations.md §23](task-relations.md#23-moving-dependents). This
subsection pins grammar, slot, freeze, and chip so every recogniser
treats MOVED like BLOCKS for exclusion and like frozen BLOCKS for
display.

```markdown
- [-] #task Ship v1 via REST [cancelled:: 2026-11-30] ^rest
  - ⛓️ **DEPENDS ON:** [[#^api-design]]
  - 🧱 **BLOCKS:** [[#^rest-load-test]]
  - 🧱 **MOVED:** [[#^mobile-app]] • [[docs#^api-guide]] → [[#^graphql]]
  - 🪢 **LINKS:** superseded by [[#^graphql]]
```

**Grammar**

```text
<indent>- 🧱 **MOVED:** <dep> • <dep> → <target>
```

- **Writer form.** `🧱` (U+1F9F1, one code point, no VS16), one space,
  `**MOVED:**`, one space, then dependents joined by `•` (U+2022 with
  one space on each side), then ` → ` (U+2192 with one space on each
  side), then exactly one target. No aliases, embeds, strikes, or
  duplicate dependents. There is exactly one target per line. A
  fan-out writes one line per target, in authored order, each listing
  exactly the dependents that now wait on that target.
- **Link form.** Same as §3: `canonical_link` from the owner's note.
  Dependents are sorted in BK21 order.
- **Reader tolerance.** All of these canonicalise:
  - the separator is `·` or `,`;
  - the arrow is `->`;
  - a link is aliased, struck, or embedded.
- **Not a line:**
  - a lowercase label (`**moved:**`);
  - a fenced, nested, blockquoted, or marker-less row.
- **Malformed** means a missing arrow, an empty side, or prose after
  the links. A malformed line is still a managed line for exclusion
  purposes; every verdict except not-a-line counts. A malformed line
  renders as plain text, like a malformed BLOCKS line.
- **Parse algorithm.** Use the §2.3 algorithm, keyed on its own
  label: link scanner first, never split on separators, and only a
  direct child of a `#task` counts. The Depends-On, BLOCKS, LINKS,
  and LINKED FROM parsers each return not-a-line for a MOVED line.

**Slot**

- After the last BLOCKS subtree; else after the Depends-On subtree;
  else the Depends-On slot (first child, or after a leading
  Cancel Log and answer).
- A later line, from a fan-out or a reopen-and-re-close, goes after
  the last existing MOVED line.
- Reuse the task's existing child indent; otherwise use the parent
  indent plus one tab. Preserve CRLF and the final-newline state.
- **Never move an existing MOVED line.**

**Frozen**

Written once by the closing commit. Reconcile and every writer leave
it alone. `bob task archive`, `bob task move`, and Ctrl+Shift+M rebase
its links like any managed line. `bob relations rename` never touches
it, because it carries no label. The membership is a snapshot of the
event: if T later hands off to U, S still says T.

Drawer detection rejects the managed MOVED row by its emoji and label
shape. It does not reserve a plain user drawer titled "Moved".

**Key invariant (MC22–MC29, invariant 5):** deleting every MOVED line
changes nothing about blocking, promotion, scheduling, successor
offers, fields, or authored edges. The next reconcile is a no-op for
those engines. Nothing reads a MOVED line as input.

**Chip** (bob-ledger-tools, frozen BLOCKS family, muted, no edit
controls):

```text
🧱 moved  ( ? Mobile app )  ( ? API guide )  →  ( / GraphQL API )
```

- The status boxes are live, as on frozen BLOCKS chips.
- Each dependent chip's tooltip reads
  `Waited on “{S}” until {date} · now waits on “{T}”`. `{date}` is S's
  `[cancelled::]` or `[completion::]` value, omitted when absent.
- A malformed line renders as plain text, like a malformed BLOCKS
  line.

**Gestures**

| Gesture | Behaviour |
| --- | --- |
| Ctrl+Shift+Enter | Refused with `🧱 MOVED is a record of a closing label · it changes no dependencies`. |
| Ctrl+Enter on a link | Closes or reopens the linked task: root-only, with no strike, no re-embed, and no tree close. |
| Alt+] / Alt+[ on the line | Cycles the linked task under the cursor; never reformats the bullet. |
| Hand edit | Never an edge change. Reconcile leaves the line alone. |

## 15. The Blocks stage (navigation-hotkeys)

The Blocks stage is the reverse writer for §6's Depends on stage. Let N
be the source task where the gesture starts, and T a task chosen in the
stage. Arrows mean “depends on”: blocking T from N stores T → N on T's
Depends-On line. The stage never reads a BLOCKS line as input.

### 15.1 Vocabulary and parity

- **Source N:** the task where the gesture starts; counted gestures have
  sources N1, N2, … in cursor order.
- **Picked T:** an open task that N will block, by adding N to T's
  Depends-On line.
- **Reverse CURRENT:** N's open direct dependents, derived by inverting
  the stage dependency edges and merging warm Tasks-cache rows whose
  dependsOn contains N's id. It is never read from N's BLOCKS line.
- **Parity invariant:** for each reverse gesture, the final bytes of
  every note equal the bytes written by the corresponding forward
  Depends on gesture or gestures.

Consequences follow the same dependency semantics (§5): T becomes
Blocked, its live links under today's open Pomodoros are consumed, and
its open prerequisites may promote. A project T blocks its residents
and descendants. Existing N follows the ordinary lane transfer, may
become In Progress, and is never stamped for its target-ID, lane, or
BLOCKS edits. A project N is never raised. A T whose Depends-On line
changes is stamped fresh on add and remove. The stage never auto-links
N into T's vacated
Pomodoro slot.

### 15.2 Entry points

| Cursor | Gesture | Opens |
| --- | --- | --- |
| A task line | Ctrl+Shift+Alt+B, or Space then ⇧B | The source task's Blocks stage; Back and empty Backspace return to the Task Card |
| A dedicated Task Link | Same | Focuses or opens the linked task's note, then opens its Blocks stage |
| A task line, counted | N<Ctrl+Shift+Alt+B>, or N<Space> then ⇧B | Counted sources: this task and the next N; each picked T gains every source |
| A Depends-On line or a BLOCKS line | Ctrl+Shift+Alt+B | The owning task's Blocks stage directly, never the link under the cursor |
| A BLOCKS line | Space | The owning task's Blocks stage directly, without a Task Card |
| An open-owner BLOCKS chip row | ＋ / hover × | Opens the stage / removes that dependent (§15.8) |
| Anywhere | Palette command Task card: Blocks (reverse Depends on), id task-card-blocks | Same as the chord |

Entry refusals close the Task Card and show a short Notice:

- A non-task bullet: Blocks requires a #task checkbox.
- A closed N: 🧱 A finished task can't block another task · reopen it first.
- N in done/ or the previous daily note: the existing read-only refusal.
- Fenced N, prose with several links, or a selection spanning tasks: the
  existing Space refusal.
- A blockquoted N: 🧱 Blocks can't be edited inside a blockquote.
- N has no id and its path cannot be encoded: 🧱 This note's path can't
  be a dependency id · add [id::] or rename the note.

### 15.3 Pool and ranking

The pool is the forward stage's pool (§6.2): Tasks cache, open buffers,
then generation-guarded chunked vault fallback when the cache is cold.
Sources are excluded. Search and navigation do no disk reads.

Reverse CURRENT is read from the dependency graph and merged with warm
Tasks-cache dependents. Today's live Task Links are read once when the
stage opens, from the open daily-note buffer or one generation-guarded
async read. The model records each linked task's Pomodoro entry label,
time range, running state, and whether the link has child notes.

With an empty query, rows rank as follows:

1. CURRENT.
2. RESULTS: tasks linked today first (running entry first, then entry
   and link order), then In Progress, Next, tasks in N's note in
   document order, then the remaining tasks in canonical order.
3. BLOCKED last. Hidden tasks are muted and last within each group.

For a typed query, match score leads and this order breaks ties. Rows
render in one RESULTS list; Blocked rows stay marked by 🔒 and keep
their consequence copy. The stage renders about 60 rows, counted over
that merged order, and then a stage-more row.

### 15.4 Task Card row and stage rows

The Task Card has a Blocks… row after Blocked by, with keycap ⇧B.
Its detail is “N tasks”, plus “· frees K” when K > 0; K counts open
dependents for which N is the last remaining reason. It comes from the
warm Tasks cache by querying open tasks whose dependsOn contains N's id.
It is omitted when the cache is cold or N has no id. The unavailable
reasons are “Blocks requires a #task checkbox” and “A finished task
can't block another task · reopen it first”, shown on the card without the
🧱; the entry Notice for a finished N keeps it (§15.2).

The stage reuses the wide bob-cnp modal and the Depends on stage's
CURRENT / RESULTS / BLOCKED sections:

    🧱 Blocks · Ask Kelly for references
    Blocks 1 · frees 1 · searching 412 open tasks · ⇥ to mark several
    [ Filter tasks ]
    CURRENT
      [?] Do cleanup tasks!             ↗ job            🔑    −
    RESULTS
      [/] Send batch applications       ↗ job  🍅 running       ＋
      [*] Draft cover letter template   ↗ job                   ＋
      [ ] Update LinkedIn headline      Line 14                 ＋
    BLOCKED
      [?] Call references               ↗ job  🔒 waits on 2    ＋
    Becomes Blocked until this is done · this task takes In Progress ·
    ⚠ removes its link from JOB 10:10–10:35 (running)
    ↑↓ navigate   ⇥ mark   ↵ block   esc dismiss

The title is 🧱 Blocks · <N text, up to 48 characters>, or 🧱 Blocks ·
N tasks for counted mode. Its icon is lucide brick-wall, falling back
to link. The results label is “Tasks this could block”; empty results
say “No matching open tasks in the vault”.

At rest, the subtitle is “Blocks K · frees F · searching P open tasks ·
⇥ to mark several”, or “Blocks nothing yet · …” when K is zero. With
marks it is “2 to block · 1 to remove · ↵ to apply”, adding “· names
this task first” when N needs an id. Counted badges show k/n block.
The subtitle also counts plain links tied to the picked tasks. Rows with a
plain link to the source appear in a `PLAIN LINKS` band between CURRENT and
RESULTS on an empty filter; the row shows `🪢 linked` or `🪢 links here` and
Enter marks the conversion with `⇄ block`.

CURRENT means N's open direct dependents. BLOCKED candidates remain
valid picks. The stage uses the existing badges: ＋ / −; 🔑 when N is
T's last remaining reason; 🍅 for a live Task Link today, labeled
“🍅 running” for the running entry; and 🔒 waits on N / 🔒 scheduled D
as in the forward stage. The 🔑 tooltip is “Last thing in its way ·
removing makes it Ready again”. The 🍅 tooltip names the Pomodoro entry
and says blocking it removes that link. Disabled reasons use
text-warning.

A fixed-height, ellipsized consequence strip sits between the list and
footer. It describes the highlighted row, or the marked batch, and
announces changes with aria-live="polite". The footer action is block on
RESULTS or BLOCKED, remove on CURRENT, and apply N with marks.

### 15.5 Keys, guards, ids, counted sources, and review

The stage uses the forward keys: Enter toggles the highlighted row and
closes; with marks it applies each mark; on a ⇄ row Enter converts the tie on one press. Tab marks or unmarks and moves
down. Escape writes nothing and allocates no ids. Back and empty
Backspace return to the Task Card. `⌃B` / `⌃⇧B` / `⌃L` / `⌃⇧L` set the highlighted pair's tie through `applyTieChange` with the same counted/batch refusals as §6.4.

A candidate is disabled when the forward stage opened on T would
disable N, or any counted source:

- N itself is excluded from RESULTS.
- A cycle is checked on the trial graph after the whole batch,
  including implicit resident-to-project edges and every open resident
  of a project T. The tooltip gives the cycle path.
- A project T is refused when N is in that project note or a descendant.
- A malformed or second Depends-On line on T disables it with “its
  Depends-On line is malformed”.
- If T or N changed after the stage opened, the commit is refused and
  the stage reopens fresh in the Blocks direction.
- Removing a current dependency is always allowed.

If a disabled cycle row already waits on N, the strip offers
`⟲ This task waits on it · ⌃⇧B reverses` only when removing that edge and
adding the reverse edge passes the live planner. A remaining cycle or another
guard leaves the ordinary reason without a chord hint.

The stage disables a row only from content it holds. Under a warm Tasks
cache a closed note's rows carry no note content, so the malformed
Depends-On, project-descendant, project-resident cycle, and cycle checks
cannot run there. Those rows are checked when the gesture is applied (§15.6
step 1): the writer reads each touched note live, rechecks the guards on the
trial graph after the whole batch, and refuses the entire gesture, writing
nothing, with a notice such as “🧱 Can't block “Bad” · its Depends-On line is
malformed”.

A blockquoted N is refused at entry (§15.2) with “🧱 Blocks can't be edited
inside a blockquote”, the reverse twin of forward's “⛓ Dependencies can't be
edited inside a blockquote”.

When N lacks a block id, the existing block-ID stage opens once when
applying the change. It suggests an id against N's note; a valid free
legacy [id::] is reused. Counted sources prompt one at a time, reserving
ids across the batch. Escape cancels the whole gesture.

For counted sources, a T already blocked by every source is removed
from all of them; otherwise missing sources are added, in cursor order.
This matches forward's add-to-all/remove-from-all rule.

For an inbox N, the inbox-route prompt runs first. After a move, T's
links and dependsOn ids follow N to its destination. The review-walk
origin continues only if the commit takes N out of today's walk; N is
not stamped, so this is uncommon.

### 15.6 One gesture writes and undo

The reverse writer is applyBlocksEdit({ sources, add, remove, today?,
stamper?, dateText? }) and returns { ok, reason?, notice, committed[],
failed[], pomodoro, blocksFailed }.

1. **Preflight:** read every source note, picked T note, and today's
   daily note live (open buffers win, else the vault) and compare each with
   the stage's open-time snapshot of the touched notes; a picked row also
   carries its staged line text, so a closed note the stage never read is
   checked by that line. Recheck the guards on the trial graph and refuse the
   entire gesture if a task changed since stage open or a guard fails. The
   writer returns the refusal notice and its caller shows it exactly once.
2. **Plan:** plan each T note's edits bottom-up with
   planDependencyEdit, threading one working copy per note. Prepare
  each source once with its id and the strongest pre-gesture lane among
  newly blocked Ts; for project T, include the project and resident
  lanes. Never raise a project source. Stamp each
   changed T once and never stamp a source. Aggregate the Pomodoro
   cleanup for newly Blocked tasks and project residents.
3. **Prepare sources first:** write each source note once. Open notes
   get one editor transaction; closed notes use a preimage-checked
   vault.process. If a source note fails, abort before any other write
   and report changed — reopen. When source and T share a note, fold
   both edits and same-note BLOCKS edits into one transaction, so one
   Ctrl+Z undoes a same-note gesture.
4. **Commit other T notes:** one write per note, with a minted T id in
   T's own write. Collect failures without rolling back other notes.
5. **Mirror:** plan each source's BLOCKS edit once from its post-prepare
   content and only Ts that committed. Never list an id not on disk.
6. **Consume:** consume Pomodoro links only for T's that committed. Today's
   daily note, when it is also written here, takes the cleanup of its own
   T's in that same transaction; every other committed T is cleaned by one
   cleanup after the writes (so a daily note that is only N's note may take
   one extra undo entry). The notice counts the links actually removed.
   Cleanup failures add “Pomodoro links not removed” and are not rolled
   back.
7. **Projects:** run the existing sub-project passes for each committed
   project T.
8. **Finish:** show one notice (§15.7) and continue the review origin.

A same-note gesture has one Ctrl+Z entry. Across notes, each open T
note has one entry; an open source can have a prepare entry and a later
mirror entry. Closed notes written by vault.process have no undo entry.
The toggle from a reverse edge back to its prior state is the Blocks
stage followed by ↵ on the CURRENT row.

Nav applies editor writes as line-level edits, never a whole-note
replacement, so the cursor stays on the task line the gesture started
on and the viewport does not move; the review-walk advance on a `]s`
landing is the one intended exception.

The forward writer and its existing tests remain byte-identical,
besides the shared duplicate-preparation fix covered by RBW6 and the
tie absorption both writers share (RBP12–RBP13): counted and marked adds
absorb the same way as single adds. Each T note's own LINKS drops fold
into its write (same-note sources fold into the one transaction), while a
pure source note's drops become a follow-up after that T commits — skipped
when the T write fails. Only added edges absorb; removals never touch LINKS
lines.

**Tie conversions.** `applyTieChange` re-reads the pair and checks the
stage snapshots before writing. Same-note LINKS changes and their LINKED
FROM mirror fold into the guarded Depends-on or Blocks transaction, so one
Ctrl+Z restores the prior tie. A same-note reversal commits both dependency
edits in that one transaction. Across notes, the dependency side commits
first; a failed dependency write leaves the relation side untouched. A
successful release adds the plain link through `applyRelationEdit`; if that
later write fails, the dependency remains released and the notice says
`· 🪢 link not added`. A cross-note reversal removes first, then adds,
reporting `· dependency reversal incomplete` on a partial failure. Chord
refusals name the pressed chord (⌃B, ⌃⇧B, ⌃L, or ⌃⇧L); an ID-less row or
owner goes through the `＋ id` prompt, and Esc writes nothing.
Dependency adds absorb plain links as above, with the honest reconcile
notice when a cross-note drop cannot be completed.

### 15.7 Notices and consequence-strip copy

Task names in notices are cleaned and cut at about 40 characters. Every
notice names T, the task that gained or lost a prerequisite, never the
source N (including the counted forms and the chip ×, which share the
writer).
| Outcome | Notice |
| --- | --- |
| One add; T was Ready | 🧱 Now blocks “Do cleanup tasks” · Ready → Blocked |
| One add; T was Next and N rose | 🧱 Now blocks “Do cleanup tasks” · Next → Blocked · takes Next |
| Add consumed a link | Append · removed 1 Pomodoro link |
| One add; T already Blocked | 🧱 Now blocks “Call references” · still Blocked (waits on 3) |
| Project T | 🧱 Now blocks project “sase” · 4 tasks Blocked · removed 2 Pomodoro links |
| One removal; T freed | 🧱 No longer blocks “Do cleanup tasks” · Ready again |
| One removal; T not freed | 🧱 No longer blocks “Call references” · still Blocked |
| Several | 🧱 Now blocks 3 tasks · 1 removed · takes In Progress |
| Counted | 🧱 2 tasks now block “Do cleanup tasks” / 🧱 2 tasks now block 3 tasks |
| Partial | Append · 1 task not updated (changed — reopen) |
| Mirror failure | Append · 🧱 BLOCKS not updated |

| Highlight or batch | Consequence strip |
| --- | --- |
| A RESULTS row | Becomes Blocked until this is done |
| T is Next or In Progress | Append · this task takes Next / · this task takes In Progress |
| T is linked today | Append · ⚠ removes its link from JOB 10:10–10:35 (running) |
| The link has child notes | Append and the 2 notes under it |
| A BLOCKED row | Also waits on this (3 open) |
| A project T | Project becomes Blocked · 4 tasks wait · ⚠ removes 2 Pomodoro links |
| A CURRENT row | Stops waiting on this · Ready again (🔑) / Stops waiting on this · still Blocked |
| A disabled row | ⟲ would create a cycle: Ask Kelly → Cleanup → Ask Kelly, or the guard reason |
| Marks | ↵ blocks 2 · removes 1 · this task takes In Progress · ⚠ removes 1 Pomodoro link |

The generated-line hand-edit notice is “🧱 BLOCKS is generated from
DEPENDS ON lines · edit it with Ctrl+Shift+Alt+B”.

### 15.8 BLOCKS chip controls

When the chips decision is yes and nav exposes api.blocks?.version >= 1,
an open owner's BLOCKS row gets a
trailing ＋ with aria-label “Edit what this task blocks”. It calls
api.blocks.openStage({ path, line }) with the row's 0-based line. Each
live chip gets a hover × with aria-label “Stop blocking <name>” and
calls api.blocks.removeDependent. Dashed stale chips and frozen
“🧱 was blocking” rows get neither control. Without api.blocks, rows
remain navigation-only; those rows and frozen rows (whose owner is closed)
keep the fallback tooltip “Generated from DEPENDS ON lines · edit on the
dependent”, since the dependent is then the only end that can edit the
edge. Clicking, Mod-clicking, and hovering chips
work as before; controls do not change line height, in Live Preview or
Reading view.

### 15.9 RB — reverse Blocks vectors

Each parity vector compares final vault bytes with the corresponding
forward gesture or gestures.

**RBP — parity**

| # | Situation | Outcome |
| --- | --- | --- |
| RBP1 | N and T share a note; T Ready; N lacks an id | N gets the prompted id and [id::]. T gains its line and field, becomes Blocked and fresh. N's BLOCKS lists T. One transaction; bytes equal forward add |
| RBP2 | T is in another note open in a background leaf | N's note is prepared, T gets one transaction, and N's BLOCKS is a follow-up; bytes equal forward |
| RBP3 | T is in a closed note | T is written through preimage-checked vault.process; bytes equal forward |
| RBP4 | T [*] → N [*]; T [/] → N [/]; project N with T [*] | Ordinary transfer; project N is never raised |
| RBP5 | T is linked under the running entry as its only child | Link is consumed and emptied entry deleted; notice says removed 1 Pomodoro link; bytes equal forward |
| RBP6 | T is a project with residents and a sub-project | Residents become Blocked and tagged #prj_is_blocked, their links are consumed, and cascade runs; bytes equal forward |
| RBP7 | T1 [*] in note A, T2 [/] in note B | N prepared once and ends [/]; bytes equal forward(T1+N) then forward(T2+N) |
| RBP8 | Counted sources N1 and N2; pick T | T's line gains N1 then N2; bytes equal forward(T + N1, N2) |
| RBP9 | dependencies.blocks_lines is false | No BLOCKS edits; N still gets an id |
| RBP10 | ↵ on CURRENT T whose only reason is N | T becomes Ready and fresh, with no [unblocked::]. N's BLOCKS drops T and is deleted when empty; bytes equal forward removal |
| RBP11 | N is an inbox task | Route prompt comes first; after the move, T's link and dependsOn id point to N's destination |
| RBP12 | same-note add over plain links both ways | T's and N's LINKS hold plain entries for each other | both entries dropped in the note writes; bytes equal forward add; notice gains `· replaced the 🪢 link` |
| RBP13 | cross-note add over plain links both ways | N's LINKS holds a plain entry for T and T's for N | T side folds into T's write, N side drops as a follow-up after T commits; bytes equal forward add |

**RBG — guards and refusals**

| # | Situation | Outcome |
| --- | --- | --- |
| RBG1 | N itself | Excluded from RESULTS |
| RBG2 | N already depends on T directly, transitively, through a project resident, or via a batch-induced cycle | Disabled with would create a cycle and path tooltip |
| RBG3 | Project T; N is in its note or descendant | inside this project / inside a sub-project of this project |
| RBG4 | T has a malformed or second Depends-On line | its Depends-On line is malformed |
| RBG5 | T or N changed after stage open | Refused and reopened fresh in Blocks direction; nothing written |
| RBG6 | N is closed, a plain bullet, in done/ or previous daily note, fenced, or blockquoted | Refused at entry with §15.2 copy; no card remains open |
| RBG7 | N's path cannot be encoded and it has no [id::] | Refused at entry |
| RBG8 | Escape from stage or block-ID prompt | Vault is byte-identical; no ids allocated |

**RBW — writes and failures**

| # | Situation | Outcome |
| --- | --- | --- |
| RBW1 | N's note changes between preflight and source write | Nothing written; changed — reopen |
| RBW2 | One T note changes between preflight and its write | Other notes land; notice says 1 task not updated (changed — reopen); N's BLOCKS omits T |
| RBW3 | Every pick is already present or absent | No write and no undo entry |
| RBW4 | N is in today's daily note and T is linked today | After T commits, the link is removed (one extra undo entry); N's BLOCKS line lands under N |
| RBW5 | Stage opened from review-walk landing on N | Walk advances only if commit takes N out of today's walk |
| RBW6 | Existing forward counted gesture with two dependents in different lanes | One preparation; no target-changed |

**RBU — stage and entry UI**

| # | Situation | Outcome |
| --- | --- | --- |
| RBU1 | Empty query | Uses §15.3 order |
| RBU2 | Today-linked rows | 🍅 / 🍅 running; strip names running entry and notes under link |
| RBU3 | CURRENT rows | 🔑 exactly when N is the last reason |
| RBU4 | Footer | block / remove / apply N |
| RBU5 | Subtitle | Correct at rest, with marks, and with name-first suffix |
| RBU6 | Task Card | Row order, ⇧B, “2 tasks · frees 1”, and unavailable reasons |
| RBU7 | Space and Ctrl+Shift+Alt+B on BLOCKS; Ctrl+Shift+Alt+B on Depends-On | Owner's Blocks stage directly |
| RBU8 | Hand edit on a BLOCKS line | New generated-line notice |

**RBC — chip controls (chips decision)**

| # | Situation | Outcome |
| --- | --- | --- |
| RBC1 | Open owner with api.blocks | ＋ shown and calls openStage with 0-based line |
| RBC2 | Hover × on a live chip | Calls removeDependent(ownerRef, { path, blockId }); notice comes from nav |
| RBC3 | Frozen line, dashed stale chip, or no api.blocks | No ＋ / × |
| RBC4 | Reading view | Same behavior as Live Preview |
