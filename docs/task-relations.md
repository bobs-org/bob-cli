# Task relations

A task can relate to any other task with an optional label, from Bob
Mac Capture (`~` / `~~`) and from the Obsidian Task Card (`l` /
`⇧L`). In either client's relation picker, typing `~` anywhere in the
task filter flips Links to ↔ Linked from in place and keeps the filter,
caret, and Open / Closed scope. These stages start Open and use `⌘X` on
macOS or `Ctrl+X` elsewhere to toggle Closed history. Linked from Closed
offers editable closed tasks in living notes; it omits read-only archives
and daily-note sources. In Bob Mac Capture, `~` / `=` also flip direction in the relation
label card (keeping the query and selection), and a `~` / `=` typed glued
to a completed relation token flips that token's direction. The relation is authored once on the source's
`🪢 **LINKS:**` line, and a generated `🪢 **LINKED FROM:**` line on
the target always converges to it. That same LINKED FROM line also
lists inert text mentions ([§19](#19-text-mentions)). Live chips
render both ends correctly. Relations never block a task or change its
schedule, priority, or freshness. The exceptions are the commit-time cancel of
[§17](#17-cancel-labels), the commit-time complete of
[§18](#18-complete-labels), a moving closing label's dependent
rewrites in [§23](#23-moving-dependents), and the successor offers
from configured labels in [§20](#20-successor-labels); successor
labels never act at commit time. A label can also hold its source's
`#agent` until the target's work has landed
([§24](#24-agent-wait-labels)). With a [close-after label](#25-close-after-labels),
finishing the target can also finish the source.

See the [Task picker scope contract](capture.md#task-picker-scope) for the
shared Open / Closed partition, exact toggle chord, and Closed ordering.

This file is the contract every implementation cites. The Rust side is
`src/native/task_relations/` (LINKS and LINKED FROM parsers, label
rules, formatters, canonical sort, slot rules, and edit planners) plus
the `reconcile_relation_lines` pass in `bob task reconcile`. The
JavaScript twins are the relation grammar in bob-navigation-hotkeys,
the live relation index and chip model in bob-ledger-tools, and the
small recognisers in task-status-cycler and block-id-prompt. Each
implementation copies the vector tables it needs from this file into
its tests, citing the vector id. If an implementation disagrees with a
vector, fix this doc first in the same change.

## 1. Vocabulary

- **Task relation** (or **relation**): a directed, optionally
  labelled edge from a **source** task S to a **target** task T. It is
  inert unless its label carries an effect. It is stored as one entry
  on S's LINKS line.
- **LINKS line**: the single managed direct-child line that holds a
  task's outgoing relations: `🪢 **LINKS:**`.
- **LINKED FROM line**: the single generated direct-child line that
  mirrors the relations pointing at a task, and the inert text
  mentions of it: `🪢 **LINKED FROM:**`. Reconcile owns it; nothing
  reads it back as input.
- **Plain link**: a LINKS entry with no label. An alias label
  counts as a label (LK5).
- **Task mention** (or **mention**): an inert, derived back-reference.
  Task S's own text contains a block link to task T. It is stored on
  T's LINKED FROM line as `[[S]] (💬 mentions)`, which reads "S
  mentions this". A mention is **not a relation**. It has no label
  and no gestures, it is never a closing label, and it never enters
  the label catalog. See [§19](#19-text-mentions).
- **Relation label** (or **label**): optional free text phrased from
  the source's side, such as `follow-up of`. Writers trim it,
  collapse inner whitespace, strip one trailing `:`, and keep the
  1–40 character result.
- **Relationship modifiers**: capture's existing umbrella for
  task-to-task modifiers. It covers `&` (depends on), `*` (blocks),
  `~` (links to), and `~~` (linked from). The existing JSON names
  (`picker.relationship`, `dependency_target`,
  `relationship_needs_text`, mode `task_dependency`) keep their
  spelling and now cover all four.
- **Cancel label**: a relation label listed in
  `relations.cancel_labels`. Committing one through an explicit
  relation gesture cancels the relation's source exactly as Task
  Card Cancel would ([§17](#17-cancel-labels)).
- **Complete label**: a relation label listed in
  `relations.complete_labels`. Committing one through an explicit
  relation gesture marks the relation's source Done exactly as that
  surface's managed Done gesture would ([§18](#18-complete-labels)).
- **Successor label**: a relation label listed in
  `relations.successor_labels`. It offers the source as a successor
  when the target is parked or done ([§20](#20-successor-labels)); it
  has no commit-time effect.
- **Merge label**: a relation label listed in
  `relations.merge_labels`. Committing one through an explicit
  relation gesture merges the relation's source into the target at
  commit time ([§21](#21-merge-labels)).
- **Agent wait label**: a relation label listed in
  `relations.agent_wait_labels`. It holds the agent of its source until
  the target's work has landed ([§24](#24-agent-wait-labels)). The source
  itself is never Blocked by it. Bob marks such a label `⧗ holds agents`.
- A **close-after label** in `relations.close_after_labels` finishes the
  source when all its targets are Done ([§25](#25-close-after-labels)).
- A **label effect** is a configured consequence of using a relation label.
  Close-after yields to existing effects. Of the other lists, only
  `successor_labels` and `agent_wait_labels` may share a label. Other
  conflicts remove the label from all affected lists.
- **Closing label**: a cancel label or a complete label. One label
  carries at most one effect.
- **Task Link** keeps its glossary meaning: a block link to an
  Obsidian task. LINKS entries are task relations, and LINKED FROM
  entries are relations or task mentions; none is ever a Pomodoro
  Task Link.

Navigation has two symmetric writers: the Links stage (writes S's
LINKS line) and the Linked-from stage (writes other tasks' LINKS
lines so they point here). Neither reads a LINKED FROM line as input.

## 2. What relations never do

A relation write, a relation line, or a relation gesture never:

- blocks, promotes, releases, or consumes a task; never flips a
  checkbox to `[?]`, and never recovers one. An
  [agent wait label](#24-agent-wait-labels) holds an *agent*, not the
  task: the task stays Ready, and only its `#agent` tag waits until the
  target's work has landed;
- counts as a Pomodoro Task Link, a plan-budget item, a completable
  sighting, or a successor anchor. A configured successor label can
  create an offer only at its target's parked or done event (§20);
  a close-after label can finish the source when the target is
  finished (§25). Neither makes the link part of a tree close.
- changes a status, lane, `[fresh::]`, `[keeps::]`, `[unblocked::]`,
  schedule, priority, `[id::]`, or `[dependsOn::]`. The only task-line
  edit a relation write may make is appending a minted `^block-id`;
- counts as a review answer, advances the `]s` walk, becomes a walk
  tier, or triggers inbox routing;
- disappears because either end closes, is cancelled, reopens, or is
  archived. Relations are history;
- except the commit-time cancel of [§17](#17-cancel-labels), which
  may cancel the source, prune its links from today's open
  Pomodoros, and recover blocked dependents; the commit-time
  complete of [§18](#18-complete-labels), which may mark the source
  Done, retire its links from today's open Pomodoros, recover
  blocked dependents, and offer successors; and the commit-time
  merge of [§21](#21-merge-labels), which copies the source's notes
  into the target and cancels the source. A configured successor
  label [offers its source when the target is parked or done](#20-successor-labels),
  but never fires when the relation is committed. A close-after label
  can [finish the waiting task](#25-close-after-labels) at a later close.

A link that needs to block a task is a dependency (`&`, `b`). A tie change that adds or removes a dependency is a dependency write, not a relation write (see [§22](#22-plain-links-and-dependencies)).

## 3. Grammar

Example:

```markdown
- [ ] #task Fix flaky capture retries ^fix-retries
  - 🪢 **LINKS:** follow-up of [[done/bob_done#^capture-star]] • [[sase#^retry-design]]
```

```text
<indent>- 🪢 **LINKS:** <entry> • <entry> • …
<entry>        := [<label> ' ']<link>
<indent>- 🪢 **LINKED FROM:** <mirror-entry> • <mirror-entry> • …
<mirror-entry> := <link>[' (' <label> ')']
<link>         := [[#^id]] | [[basename#^id]] | [[dir/note#^id]]
```

### 3.1 Writer form

- Starts with `🪢` (U+1FAA2, one code point, no VS16), one space, the
  bold label, and one space. Entries are joined by `•` (U+2022, one
  space on each side).
- No aliases, embeds, strikes, or duplicate targets.
- A line that would hold no entries is deleted, with no placeholder.

### 3.2 Labels

A label reads "S ‹label› T". Writers trim it and collapse whitespace
runs to one space, strip a trailing `:`, and require 1–40 characters.

- A label may not contain `[`, `]`, `(`, `)`, `"`, `\`, `|`, `•`,
  `*`, `~`, or a control character.
- It may not start with `·` or `,`.
- Case is preserved. Suggestions dedupe case-insensitively.
- Readers accept any length that obeys the character rules.
- **Reserved `💬` (U+1F4AC).** A label may not start with `💬` except
  the exact stored mention spelling `💬 mentions` on LINKED FROM,
  after the usual collapse. See [§19](#19-text-mentions).

### 3.3 Parse algorithm

Run the shared `block_link_spans` scanner first and never split on
separators, because an alias can contain one.

1. Find the block links first (the shared link scanner already
   handles aliases, `!`, and `~~`), then check what surrounds them.
2. After each link, skip one separator (`•`, `·`, or `,`) and
   whitespace. The text up to the next link is that entry's label.
3. A struck (`~~[[…]]~~`) or embedded (`![[…]]`) link is accepted and
   canonicalised.
4. An aliased link's alias becomes the label only when no label
   precedes it.
5. On LINKED FROM, a `(label)` after a link is its label.

### 3.4 Reader tolerance

Writers canonicalise all of these:

- the glyph is missing, or is `🔗`;
- the authored label is `LINKS` or `LINKS TO`; the mirror label is
  `LINKED FROM` or `BACKLINKS`. Labels must be bold and uppercase;
- the separator is `·`, `,`, or whitespace instead of `•`;
- the line is in any direct-child slot.

### 3.5 Not a line

- Non-bold `LINKS:` (the 660 `ref/` note links are plain text);
- lowercase labels, and `RELATED` / `SEE ALSO`;
- anything that is not a direct child of a `#task`;
- fenced, nested, blockquoted, or marker-less lines.

### 3.6 Malformed

- Text after the last link;
- a label that breaks the character rules;
- a half-typed link, a bare note link, or a heading link;
- separators only;
- on LINKS, any `💬…` label;
- on LINKED FROM, any `💬…` label other than exactly `💬 mentions`
  (after collapse).

A `💬…` label on LINKS is warned about and left untouched, as any
other malformed label. Every authored writer refuses a `💬…` label
with `💬 is reserved for text mentions`. That covers capture `|` /
`||`, the nav Links and Linked-from stage label fields,
`bob relations rename` / `hide` / `unhide` / `reverse`, and
`relations.cancel_labels` / `complete_labels` (an invalid entry is
warned about and dropped).

A malformed line is left untouched and warned about
(`malformed_links_line` / `malformed_linked_from_line`). Writers never
insert a second line beside one. An authored write to a malformed
LINKS line is refused with "its LINKS line is malformed".

### 3.7 Cross-parse

The Depends-On, BLOCKS, LINKS, and LINKED FROM parsers each return
not-a-line for the others' lines (LK19, MC15).

## 4. Slot and order

```markdown
- [ ] #task T ^t
  - ❌ **CANCEL LOG**        (first, if present)
  - ⛓️ **DEPENDS ON:** …     upstream
  - 🧱 **BLOCKS:** …         downstream
  - 🧱 **MOVED:** …          closing-label hand-off record (§23)
  - 🧩 **Sub-projects:** …   legacy row; sync retires it into the host catalog
  - 🪢 **LINKS:** …          what T relates to (authored)
  - 🪢 **LINKED FROM:** …    what relates to T (generated)
  - user children, 🗓️ SCHEDULE LOG, 🛠️ WORK LOG …
```

- **Slots.** LINKS goes after the last direct-child subtree of Cancel
  Log, answer, Depends-On, BLOCKS, MOVED, or a legacy Sub-projects row. Otherwise it is the first
  direct child. LINKED
  FROM goes after the LINKS subtree when one exists, otherwise in the
  LINKS slot.
  - Reuse the task's existing child indent, otherwise use the parent
    indent plus one tab.
  - Preserve CRLF and the final-newline state.
- **Existing lines are never moved.** A Depends-On, BLOCKS, MOVED, or
  Legacy Sub-projects rows stay in place and can anchor LINKS. Sync
  retires them into the separate host catalog; it never writes a new row.
- **LINKS order is authored.** New entries are appended. Re-linking an
  existing target with a different label relabels it in place; with
  the same label it is a no-op.
- **LINKED FROM order is canonical.** Sort by canonical link text
  after ASCII case-folding, comparing Unicode code points, with raw
  code-point order as the tie-break: exactly BK21. Same-note entries
  therefore come first. JS compares code points, never UTF-16 units.
- **Duplicates.** A writer that touches a task with two LINKS lines
  merges the later line's entries into the first (appended, first
  label wins) and deletes the later one. On duplicate targets within
  one line, the first entry wins. Reconcile keeps the first LINKED
  FROM line and deletes the rest.

## 5. Identity and minting

- **Edge identity is (S, T),** each resolved by vault-relative path
  plus block id. A source holds at most one entry per target. A → B
  and B → A are independent edges, and cycles are allowed.
  Self-relations and non-task targets are refused.
- **The target needs a `^block-id`.** Pickers show `＋ id` and run
  the existing new-block-ID step (nav `showBlockIdStage`; capture
  `requires_block_id` / `block_id_suggestions` plus
  `capture-task-id`). Completion, dry-run, and Escape mint nothing. An
  id-less archived target is disabled ("archived tasks can't get an
  id").
- **The source needs a `^block-id` only for the mirror.** Interactive
  nav gestures never append that id without asking. Links to, Linked
  from, labelled ⌃↵, Tab-marked batches, counted `N<Ctrl+Shift+L>`,
  merge and move label commits, and plain-link tie chords (`⌃L` /
  `⌃⇧L`) show the New block ID stage pre-filled with the SB mint
  (`mintDependentBlockId` / `mint_block_id(description, used)`, §11.7
  of the dependency contract). ↵ writes the chosen id in the same
  transaction or batch; Esc, q, or Ctrl+[ cancel the whole gesture
  with nothing written — no LINKS edit, no target preparation, no
  mirror. Target `＋ id` prompts still come first; several id-less
  sources are named one at a time (`ID k of n`). Reconcile, capture
  (including `&` on an explicit existing dependent), hand-edit
  mirrors, mention courtesy writes, project conversion and promotion,
  task split, and task-status-cycler successor / keep-moving picks
  still mint silently.
  - No `[id::]` is ever added.
  - When `relations.linked_from_lines` is false, no source is minted
    and interactive gestures prompt nothing for the mirror.
  - In `~~`, the new task is the _target_, so it is always minted.
- **Never emit a link to an id that will not be on disk after the
  write.** Reconcile skips listing a source whose mint would land in a
  note that is quiet-deferred this run (BR5).
- **Link form.** Use `canonical_link` from the owning note:
  `[[#^id]]`, then `[[basename#^id]]`, then `[[dir/note#^id]]`. A
  `done/` source or target always keeps the explicit
  `[[done/…#^id]]` form, the only form the hooks resolve into
  archives.
- **A broken link is never rebound** by title or by a reused id.
  Supported moves (`bob task move`, Ctrl+Shift+M, `bob task archive`,
  and Obsidian renames) already rewrite links on every line.

## 6. The LINKED FROM projection

```text
sources   = #task lines with a LINKS line or a mention occurrence in:
            active notes (writable)
            ∪ the previous daily note (read-only) ∪ every .md under done/ (read-only)
edges     = { (S, T, label) : an entry on S's LINKS resolves to #task T ∧ T ≠ S }
            (unresolved, non-task, self, and malformed are warned and omitted; never pruned from LINKS)
pairs(T)  = { S : S's own text holds ≥ 1 occurrence of T under M1–M6, S ≠ T }
mirror(T) = sort_canonical( { (S, label) : (S, T, label) ∈ edges }
                          ∪ { (S, "💬 mentions") : S ∈ pairs(T)
                                ∧ no dependency joins (S, T)
                                ∧ S has no relation entry for T } )
T owns a LINKED FROM line ⇔ mirror(T) ≠ ∅ ∧ T is writable (not done/, not the previous daily note)
```

Mention occurrences follow M1–M8 in [§19](#19-text-mentions). Storage
is never grouped; only the chips group. The sort order is the existing
canonical BK21 order.

- **Open or closed T** gets a maintained mirror. Unlike BLOCKS, it
  never freezes.
- **Never prune on uncertainty.** If S's LINKS line is malformed, or
  S's note has duplicate block ids, existing LINKED FROM entries
  naming S are kept and S is never newly added.
- **The `done/` read is narrow.** Byte-prefilter every `done/**/*.md`
  for `LINKS`, and when mentions are enabled also admit notes that
  contain both `#task` and `#^`. Parse only those files, and never
  write there during reconcile. The explicit rename exception below
  changes label spans only. Document it beside the exact-`done/`-target
  exception in `docs/task-status-hooks.md`.
- **Rename exception (LR7).** `bob relations rename` rewrites matching
  label spans in `LINKS` and `LINKED FROM`, including `done/` and the
  previous daily note. It preserves each edge and every other byte;
  no other relation writer can change those notes. A reversed rename
  ([RV10](#rv10-reversing-a-label))
  may move an edge's entry between the two ends' LINKS lines,
  including in `done/`. It still never changes a status, a field, or
  another byte.

## 7. Reconciliation

Reconcile is the authority for LINKED FROM. Gestures and capture make
early courtesy writes, and closes, vim edits, agent edits, moves, and
failed follow-ups are repaired by reconcile.

1. **New pass `reconcile_relation_lines`** in
   `task_status_hooks/relations.rs`. It runs right after
   `reconcile_blocks_lines`, over the re-parsed text, with the same
   structure.
2. **Owners to check:** every T with mirror(T) ≠ ∅, including
   mention pairs under M7, plus every writable task that already has
   a LINKED FROM child. Byte-prefilter for `LINKED FROM` /
   `BACKLINKS`; when mentions are enabled, also admit notes that
   contain both `#task` and `#^`. Never walk every task's children.
3. **Steps for each owner:** collect mention pairs per source, apply
   M7 (relation entries first, then `(link, Some("💬 mentions"))` only
   for identities still absent), mint missing source ids whose entry
   will be stored (mention mints included, under LR5), render against
   the post-mint state, then call the cli-core mirror planner with
   the desired entries:

   | Existing line | Result |
   | --- | --- |
   | missing | `inserted` |
   | different entries or labels | `rewritten` |
   | same entries, non-canonical | `canonicalized` |
   | not desired | `removed` |
   | duplicates | keep the first (`deduplicated`) |
   | any malformed LINKED FROM child | leave every LINKED FROM child of that owner alone and warn |

4. **Guarded output.** The edits are structural. They join the
   reconciled set, so the 2 s quiet interval, preimage checks,
   recovery snapshots, and `pre_reconcile` originals all apply.
5. **Reconcile never edits a LINKS line except the [§22](#22-plain-links-and-dependencies) fold,** which drops plain entries on dependency-joined pairs. The fold is a narrow exception that must not grow into general relation rewriting. Otherwise reconcile only reads, warns, and mints.

## 8. Immediate writers

| Writer | Behaviour |
| --- | --- |
| capture `~` / `~~` (CLI and Bob Mac Capture through bob) | S's LINKS edit, any minted ids, and T's LINKED FROM edit go into **one staged batch** via the cli-core delta planner. A skipped mirror (archived or previous-daily T, a malformed mirror, or the kill switch) is reported, never fatal. |
| nav Links / Linked-from stages, chip ×, Ctrl+D, api `removeLink` | Same note: one transaction, one Ctrl+Z. Cross note: S commits first, then a best-effort follow-up per touched T (open editor with the relations machine-write annotation, else a preimage-checked `vault.process`). On failure the notice gains `· 🪢 LINKED FROM not updated`, and nothing rolls back. |
| nav hand-edit mirror (cursor leaves an edited LINKS line; undo re-arms) | Diff the burst baseline's (target, label) set against the final set, then mirror the difference as follow-ups. |
| nav mention courtesy write | When the cursor leaves an edited line and the note's mention pairs changed, write T's LINKED FROM. Same note: one transaction with any S mint. Cross-note: preimage-checked follow-up. Silent on success and failure. Diffs the whole note's pairs, not one owner's subtree. |
| capture mention mirror | A capture whose written notes change mention pairs stages T's LINKED FROM entry and S's mint in the same all-or-nothing batch. A draft with no task block links produces byte-identical output to today. |
| Hand edit of LINKED FROM | Never an edge change. A notice appears once per burst, and reconcile restores the line. |
| Ctrl+Shift+M move, `bob task move`, `bob task archive`, Obsidian rename, project promotion | The LINKS line moves with its task (onto `^prj` for promotion), and generic link rebasing applies. Reconcile re-sorts and repairs the mirrors. |
| Closes, cancels, reopens | Keep both relation lines. A managed close checks [close-after labels](#25-close-after-labels) on waiting tasks. Reopening leaves those tasks alone. |
| Add or relabel to a close-after label | Store the link. Both tasks keep their status, even if the target is already Done. |
| Cancel-label commit | [§17](#17-cancel-labels). An explicit add or relabel into a cancel label cancels the source as Task Card Cancel would. |
| Complete-label commit | [§18](#18-complete-labels). An explicit add or relabel into a complete label marks the source Done as that surface's managed Done gesture would. |
| Highlights annotation tasks (opt-in via `highlights.annotation_task_relation`) | Writes only the new task's LINKS line, at creation time. There is no mint and no mirror (reconcile does both); existing LINKS lines are never edited. It is not an explicit gesture, so §17/§18 never fire. |
| `bob ref create -R` ([link to the task that asked](highlights-create.md#relate-to)) | Writes the new reading task's LINKS line once, including in a queued insert. Uses `highlights.report_task_relation` when set. An invalid or immediately closing label warns and gives a plain link. Reconcile adds the mirror. A [close-after label](#25-close-after-labels) only acts on a later finish. |

All writers share one planner, implemented in Rust with a JS twin and
pinned by the same LW vectors. Writers compare canonical output
before writing, so a no-op writes nothing and adds no undo entry.
Writes stamp nothing.

## 9. Gestures on relation lines

| Gesture | LINKS line | LINKED FROM line |
| --- | --- | --- |
| Space | Opens the owner's Links stage | Opens the owner's Linked-from stage |
| Ctrl+Shift+L / Ctrl+Shift+Alt+L | Act on the owning task, never the chip under the cursor | Same |
| Ctrl+Shift+Enter | Refused: `🪢 LINKS entries are relations, not Task Links · edit them with Ctrl+Shift+L` | Refused with the generated-line notice |
| Ctrl+Enter / Alt+] / Alt+[ on a link | Acts on the linked task root-only. A managed finish also checks [waiting tasks](#25-close-after-labels). No strike, re-embed, tree close, or reformat. | Same |
| Hand edit | Mirrored when the cursor leaves the line | `🪢 LINKED FROM is generated from other tasks' LINKS lines and text · change it with Ctrl+Shift+Alt+L` once per burst |
| Ctrl+D on the Task Card row | Links to: removes every outgoing link and its mirror entries | Linked from: refused with the generated-line notice |
| Chip × / stage remove on a mention entry | n/a | Refused: `💬 This comes from a link in ‹S›'s text · edit it there (↵ opens it)`. A mixed pair's × removes only the relation; nav then downgrades the entry to a mention. |

On a dedicated Task Link bullet, Ctrl+Shift+L / Ctrl+Shift+Alt+L act on the linked task, opening its note first (LG18).

## 10. Chips

Chips render a live relation index (§11), never the stored mirror.

- **Anatomy.** Reuse the `bob-dep-row` / `bob-dep-chip` family: a
  mini status checkbox from `--task-status-*`, about 40 characters of
  description, `↗ note` for cross-note entries, a hover preview, and
  click / Mod-click. The row accent stays neutral. **Colour carries
  status, never direction.** Closed and archived targets are dimmed
  and never struck. `#hide` tasks are muted. There is no new palette,
  and no `frees` / `waiting on` badges.
- **Labels** are a muted small-caps pill on the arrow side.
  - LINKS: `‹label› → (chip)`.
  - LINKED FROM: `‹inverse› (chip)` for a known label (the inverse
    rule below), otherwise `(chip) · ‹label› → this`.
  - Rows with labels wrap one entry per visual row. Unlabelled rows
    wrap between chips. Chips never change line height.
- **Row label.** `🪢 links to` / `🪢 linked from` starts the row in
  Live Preview and Reading view and shares the list marker's first
  line: a Live Preview row is bounded to the width left after the
  marker, so a labelled row never wraps below a stranded bullet. With
  [task anatomy marks](task-anatomy.md) on, the slot glyph (↗ / ↙)
  names the row and the label's `🪢` is hidden (`linked from`); the
  emoji returns with that toggle off.
- **Stale and broken.** A stored LINKED FROM entry that is no longer
  live is dashed, with the tooltip `No longer links here · refreshes
  on the next reconcile`. A stored mention that is no longer live
  uses the same dashed style, with
  `No longer mentioned here · refreshes on the next reconcile`. A
  live edge missing from the text is appended in canonical order. A
  LINKS entry whose target cannot be resolved is a dashed
  `⚠ ^id not found`.
- **Collapse.** Three or more closed chips on a row collapse to
  `✓×N`, which expands on click. The LC9 collapse applies per group
  once mentions are present. More than five open mentions show the
  first five plus a `+N more` toggle.
- **Controls** (only when nav `api.relations?.version >= 1`):
  - a trailing ＋ on LINKS (aria "Link this task to another") opens
    the Links stage;
  - a trailing ＋ on LINKED FROM (aria "Choose a task that links
    here") opens the Linked-from stage;
  - a hover × on each live LINKS chip (aria "Unlink ‹name›") removes
    the link;
  - a hover × on each live relation LINKED FROM chip (aria "Remove
    the link from ‹name›") calls `removeLink(S, T)`. The notice
    names S's note. Mention chips have **no ×**.
- **Mentions** on LINKED FROM ([§19](#19-text-mentions)): relations
  come first, then a hairline dotted divider, then one visual row per
  mention (`💬 mentioned in` / `💬 embedded in` pill, chip, optional
  quote, context card). A row that holds only mentions has no
  divider. Mixed pairs keep the relation chip and add a trailing
  `💬`. Embed-echo hides `embedded in` entries whose source note is
  the transclusion host.
- **Toggle.** `toggle-dependency-chips` covers both relation rows too.
- **Without the plugin**, both lines still read as English.

**Inverse phrases** (display only; case-insensitive match; never
stored). Named pairs the participle rule cannot produce:

| Stored label | Shown on LINKED FROM |
| --- | --- |
| `closed after` | `closes` |
| `merged into` | `merged from` |
| `recurred from` | `recurred to` |
| `recurred to` | `recurred from` |
| `duplicate of` | `duplicated by` |
| `follow-up of` | `followed up by` |
| `split from` | `split into` |
| `starts after` | `starts before` |

Bob uses `recurred from` to link one occurrence of a repeating task to
the previous one. Both directions are reserved. They never trigger a
cancel, completion, merge, or successor offer. Bob warns and skips
either label in any of those config lists. Neither appears in suggestions,
shell completion, or the default `bob relations list`. You can still type
the label, see its mirror, and see its count with `bob relations list --all`.
This reservation writes no hide preference.

Every other two-word label of the form `‹participle› by` derives an
inverse: `inspired by` → `inspires`, `blocked by` → `blocks`,
`verified by` → `verifies`, `cancelled by` → `cancels`,
`co-authored by` → `co-authors`, `written by` → `writes`. Otherwise
LINKED FROM falls back to `(chip) · ‹label› → this`. Longer phrases
such as `followed up by`, and `‹verb›s` labels such as `polishes`,
stay uninverted. `bob relations list` shows each label's inverse in
the `⇄` column.

The nav Linked-from stage's CURRENT rows use the same rule.

## 11. The live relation index

bob-ledger-tools keeps a raw-text relation index and publishes it as
`api.relationIndex` v2:

- **Startup scan.** A chunked, generation-guarded scan with a cheap
  prefilter: skip files whose metadata cache has no `#^` block links,
  then text-prefilter for `🪢`, `**LINKS`, `**LINKED FROM`, or
  `**BACKLINKS`. When mentions are enabled, notes that already passed
  the `#^` filter are scanned for mention occurrences even without a
  relation glyph. The scan includes `done/`, as read-only sources.
  Paths with an exact `_conflicts` segment are never admitted as
  sources, editor overlays, or resolved targets.
- **Updates.** Reparse per file on `metadataCache.changed`, and handle
  vault `delete` and `rename`. Overlay the active editor's unsaved
  text, so a just-typed entry shows at the target before save. Conflict
  copies remain excluded after updates and renames.
- **Publishing.** Forward (`S → [(T, label)]`) and reverse
  (`T → [(S, label)]`) maps are published together under one
  generation, so a count and its rows never disagree. Targets resolve
  by `getFirstLinkpathDest` plus the file's cached block ids. Status
  and text come from the Tasks memo, falling back to the cached line
  for notes the memo omits (`done/`). Mention reverse rows share that
  generation. When `relations.linked_from_mentions` is false, no
  mention rows are published and `scanMentions` returns `[]`.
- **API.** `api.relationIndex` v2 exposes `version`, `generation`,
  `ready()`, `outgoing(path, blockId|line)`, `incoming(path,
  blockId)`, and `labelSuggestions(prefix?) → [{label, count}]`
  (case-insensitive dedupe, count order; never the reserved
  `💬 mentions` spelling). `incoming()` and `outgoing()` keep
  returning **relations only**. New `linkedFrom(path, blockId)`
  returns typed rows `{kind: "relation", …}` and
  `{kind: "mention", …}` as [§19](#19-text-mentions) specifies. New
  pure `scanMentions(content, path)` returns that note's resolved
  `(S, T)` pairs. Chips subscribe through `onChange`. v1 consumers
  see a stored `(💬 mentions)` entry as an ordinary labelled row
  (MN16).

## 12. Kill switch, outputs, and warnings

```yaml
relations:
  linked_from_lines: true # write 🪢 LINKED FROM mirrors (task-relations.md)
  linked_from_mentions: true # inert (💬 mentions) entries; see §19
```

Rust, nav, and ledger-tools read both keys from
`~/.config/bob/config.yml` (`BOB_CONFIG_FILE` / `XDG_CONFIG_HOME`).
An invalid `linked_from_lines` value falls back to `true` and warns.
An invalid `linked_from_mentions` value falls back to `true` and
warns, in the same wording pattern.

- With `linked_from_lines: false`, reconcile removes every LINKED
  FROM line on writable tasks, mints nothing, and leaves LINKS alone,
  so the switch is lossless.
- With `linked_from_mentions: false`, reconcile removes only
  `(💬 mentions)` entries on writable tasks, deleting a line left
  empty, and mints nothing for mentions. Plugins show no mention
  chips, and nav and capture write none. Flipping it back rebuilds
  byte-identical lines (MN13).
- Gestures and capture write no mirror and mint no source when the
  matching switch is off.

**`bob task reconcile` JSON** gains `linked_from_line_updates`,
`minted_relation_source_block_ids`, and `relation_warnings[]`
(`{kind, path, line, message}`), where `kind` is one of
`malformed_links_line`, `malformed_linked_from_line`,
`unresolved_relation_link`, `relation_target_not_task`,
`self_relation`, or `duplicate_block_id`. Additive mention fields
(`schema_version` unchanged):

- `linked_from_line_updates[]` rows gain `mentions_added` and
  `mentions_removed`, the mention subsets of `added` and `removed`.
- `minted_relation_source_block_ids[]` rows gain
  `reason: "relation" | "mention"`. A source minted for both reports
  `relation`.
- A new top-level `mention_edges` counts listed mention entries.
- No new warning kinds. Human output shows mention counts in the
  existing `🪢` group, in its style, for example `+2 💬`.

`--dry-run` previews all of it.

**Plain-link tie fields.**
The row shape and field names are pinned in
[§22](#22-plain-links-and-dependencies): reconcile `absorbed_plain_links[]`,
per-item capture `absorbed_plain_links[]` plus `subsumed_by: "dependency"` on
subsumed `relation_updates[]` rows, and capture-complete `dependency_tie`
(`"prerequisite" | "dependent"`) plus `plain_link` (`"to" | "from" | "both"`).

**Capture JSON** (every `schema_version` stays 1; additive only):

- `capture-parse`: span kinds `relation_sigil`, `relation_note`,
  `relation_block_id`, `relation_label_separator` (covering both pipes
  for `||`), and `relation_label`; top-level and per-item `relations[]`
  (`{raw, direction: "to"|"from", note, block_id, quoted, hidden, label,
  label_range, range}`, with `hidden` only for the `||` spelling),
  omitted when empty; needs `relation_target` and `relation_label`
  (an empty `||` probe is the `relation_label` need); top-level
  `relation_grammar: 1` whenever the draft contains a `~` byte.
  Drafts without `~` are byte-identical to today, as is every `|`
  spelling. Relations never appear in `dependencies[]` or
  `blocked_tasks[]`. `~note:id|||label` is an `invalid_relation`
  teaching `use || to hide a label, | to name one`.
- `capture-complete`: contexts `relation_to` and `relation_from`
  (the `DependencyCandidate` shape, plus `already_linked`,
  `existing_label`, `label_description` (the sentence for that label,
  when it has one), `dependency_tie` (`prerequisite` when the owner
  waits on the row, counting vault edges and the same item's typed `&`;
  `dependent` when the row waits on the owner, counting vault edges and
  the same item's typed `*`; omitted when neither), the deprecated alias
  `also_prerequisite` (true exactly for `prerequisite` rows, retained
  for one release train), and `disabled_reason`); `&` / `*` rows add
  `plain_link` (`to` / `from` / `both` from vault LINKS only, omitted
  when none);
  context `relation_label` with catalog-backed `suggestions[]` (visible rows
  `{label, key, count, replacement, hide_replacement, inverse?}` and a leading
  typed row `{label, key, replacement, hide_replacement, typed: true,
  existing?, count?, hidden?, disabled_reason?}`); hidden rows are omitted
  except for an exact typed match. A `||` probe keeps its pipe count in
  `replacement` and gains `one_off: true`, with `hide_replacement` always
  the `||` form. The response includes `hidden_count` in this context.
  Typed key matches use the catalog display spelling. Rows also carry
  each label's sentence, and the typed row says when a new label needs one
  ([RV7](#rv7-contracts)). Shell
  completion gains `links to` / `linked from` groups.
- `capture-task-id`: `relation_to_replacement` (`~note:id`) and
  `relation_from_replacement` (`~~note:id`).
- `capture` / `--dry-run`, per item: `relation_updates[]`
  (`{direction, source, target, label, label_description?, previous_label,
  action: added|relabeled|unchanged}`, where each end's `line` is its line in the
  saved note), with optional
  `subsumed_by: "dependency"` on a plain-link no-op,
  `linked_from_line_updates[]`,
  `minted_relation_block_ids[]`, `mirror_skipped[]`
  (`{reason: archived_target|previous_daily_target|malformed_line|disabled}`),
  and `relation_label_hides[]` (`{label, key, existing_count, was_hidden,
  action: hide|already_hidden}`), plus a `hides_existing_relation_label`
  warning object (`{code, label, count, message}`) when a one-off hides a
  visible existing label and a `relation_label_hide_failed` object
  (`{code, message}`) when the journal append fails. Mention mirrors
  appear in the existing `linked_from_line_updates[]` with the same
  `mentions_added` / `mentions_removed` fields; mints appear in
  `minted_relation_block_ids[]` with `reason: "mention"`; skips use
  the existing `mirror_skipped[]` reasons. A draft with no task block
  links produces byte-identical output to today.
- When `~` / `~~` names a pair already tied by a dependency, the update
  is `unchanged`, `subsumed_by: "dependency"`, and the item carries one
  `plain_link_subsumed_by_dependency` warning:
  `"~T" adds nothing: a dependency already ties these tasks · give it a |label to relate them`.
  A same-item dependency and plain-link request for the same resolved
  target refuses with `dependency_and_plain_link`; labelled relations
  remain allowed.

## 13. Guarantees

1. **Single source (LR11).** Delete every LINKED FROM line and run
   reconcile once: the lines come back byte-identical, and a second
   run changes nothing. Mention entries are included (MN14).
2. **Inertness (LR18, LX13, LG13, MN17).** Adding, removing, or
   relabelling any relation, and adding or removing any mention,
   leaves every status, lane, field, schedule, Pomodoro section, and
   Depends-On / BLOCKS line byte-identical, apart from a minted
   `^id`. A tie change that adds or removes a dependency is carved out:
   it is a dependency write, so it follows dependency freshness and lane
   rules (see [§22](#22-plain-links-and-dependencies)). The other carve-outs are the commit-time cancel of
   [§17](#17-cancel-labels), the commit-time complete of
   [§18](#18-complete-labels), and a moving closing label's dependent
   rewrites of [§23](#23-moving-dependents).
3. **Engine agreement (LW14, LK\*, MN22, and PT).** Rust and JS agree on
   every LK, LW, LM, MN, and PT vector, malformed cases included. The PT
   vectors live in [§22](#22-plain-links-and-dependencies) and
   `tests/fixtures/plain_link_ties/vectors.json`.
4. **Live view (LC8).** Chips render from the live index, never from
   the stored mirror.
5. **Convergence (LR3).** Canonical sorting makes two machines produce
   the same bytes, and the next reconcile heals any textual conflict.
6. **Read-only respect (LR7).** Relation writes leave `done/` and the
   previous daily note alone, except `bob relations rename`, which
   rewrites relation-label spans only and preserves every other byte.
   A reversed rename may move an edge between the two ends' LINKS
   lines, including in `done/`, and still never changes a status.

## 14. Lifecycle

- **Close, cancel, reopen S or T.** The links remain as history. A
  managed finish of T can finish S under [§25](#25-close-after-labels).
  Canceling T without a replacement leaves S open. Reopening S leaves
  it open until another qualifying finish or an explicit repair.
- **Relabel away from a cancel label, or unlink.** S stays
  Cancelled. Nothing ever reopens because of a label
  ([§17](#17-cancel-labels)).
- **Relabel away from a complete label, or unlink.** S stays Done.
  Nothing ever reopens because of a label
  ([§18](#18-complete-labels)).
- **Archive S.** Link repair rewrites T's mirror entry to the
  `[[done/…#^s]]` form; reconcile keeps it unchanged (LR22).
- **Archive T.** No mirror is written in `done/`; chips show the live
  view only.
- **Move or rename S or T.** Generic link rebasing applies on every
  line; reconcile re-sorts and repairs the mirrors (LR10).
- **T deleted.** The LINKS entry stays, warned as
  `unresolved_relation_link`, and chips show `⚠ ^id not found`. It is
  never auto-removed.
- **S deleted.** Its edges vanish with its note; the next reconcile
  removes the orphaned mirror entries.
- **Duplicate ids.** A source whose note carries a duplicate `^s` is
  not listed, with a `duplicate_block_id` warning (LR23).
- **Raw cut-and-paste.** A pasted LINKS line is authored data and is
  kept; a pasted LINKED FROM line is regenerated on the next
  reconcile.
- **Adopting old idioms.** Hand-written `Merged into [[…]]`, `See
  [[…]]`, and other block links in a task's own text now surface as
  mentions on the target's LINKED FROM line
  ([§19](#19-text-mentions)). They are never adopted as relations.
  Plain `**RELATED:**` bullets remain unadopted.

## 15. Conformance vectors

### LK — parse

| # | Line (direct child of a `#task` unless stated) | Verdict |
| --- | --- | --- |
| LK1 | `🪢 **LINKS:** [[#^a]]` | accept: 1 entry, no label, canonical |
| LK2 | `🪢 **LINKS:** follow-up of [[done/bob_done#^cap]] • [[sase#^retry]]` | accept: labels `follow-up of`, none; canonical |
| LK3 | `🪢 **LINKS:** see [[#^a]] · merged into [[b#^c]]` and the `,` / whitespace-only separator forms | accept 2; canonicalise separators |
| LK4 | `**LINKS:** [[#^a]]`, `🔗 **LINKS:** [[#^a]]`, `🪢 **LINKS TO:** [[#^a]]` | accept; canonicalise glyph and label |
| LK5 | `🪢 **LINKS:** [[#^a\|merged into]]` | accept; alias adopted → `merged into [[#^a]]` |
| LK6 | `🪢 **LINKS:** see [[#^a\|x]]` | label `see`; alias dropped |
| LK7 | `🪢 **LINKS:** ~~[[#^a]]~~`, `🪢 **LINKS:** ![[#^a]]` | accept; canonicalise |
| LK8 | `🪢 **LINKS:** see [[#^a]] • see also [[#^a]]` | accept; the canonical form keeps the first entry |
| LK9 | `🪢 **LINKS:** see:   also [[#^a]]` | label `see: also`; whitespace collapsed (`:` stripped only when trailing) |
| LK10 | `🪢 **LINKS:**` | empty |
| LK11 | `🪢 **LINKS:** [[#^a]] until Friday` | malformed (trailing prose) |
| LK12 | `🪢 **LINKS:** [[#^a`, `[[note]]`, `[[note#Heading]]`, `• ,` | malformed |
| LK13 | `🪢 **LINKS:** see (old) [[#^a]]`, `"quoted" [[#^a]]` | malformed (label characters) |
| LK14 | `- LINKS: [[ref#^a]]`, `**links:** [[#^a]]`, `**RELATED:** [[#^a]]`, `**SEE ALSO:** [[#^a]]` | not-a-line |
| LK15 | LK1 fenced, as a grandchild, blockquoted, without a list marker, or under a non-task | not-a-line |
| LK16 | `🪢 **LINKED FROM:** [[bob#^fix]] (follow-up of) • [[#^b]]` | accept 2 with labels |
| LK17 | `**BACKLINKS:** [[#^b]]` | accept as LINKED FROM; canonicalise |
| LK18 | `🪢 **LINKED FROM:** [[#^b]] extra`, `[[#^b]] (a) (b)` | malformed |
| LK19 | each relation line through the Depends-On, BLOCKS, and the other relation parser, and DP1 / BK1 through both relation parsers | not-a-line both ways |
| LK20 | mirror entries `[[zeta#^e]]`, `[[élan#^d]]`, `[[cash#^c]]`, `[[Cash#^a]]`, `[[#^b]]` | sorted `[[#^b]] • [[Cash#^a]] • [[cash#^c]] • [[zeta#^e]] • [[élan#^d]]` |

### LW — planner writes (LINKS and LINKED FROM)

| # | Situation | Outcome |
| --- | --- | --- |
| LW1 | S has no LINKS; add T, unlabelled | `🪢 **LINKS:** [[T]]` inserted in the §4 slot |
| LW2 | add T with label `see` to an existing line | ` • see [[T]]` appended |
| LW3 | re-add T with the same label | no-op (`unchanged`); byte-identical |
| LW4 | re-add T with a new label | relabeled in place; order kept |
| LW5 | remove the only entry | line deleted |
| LW6 | remove a middle entry | line rewritten; the others keep their order |
| LW7 | Cancel Log, Depends-On (nested child), BLOCKS, and a legacy Sub-projects row | LINKS after the legacy subtree; LINKED FROM right after LINKS |
| LW8 | no managed children; user child and Schedule Log present | LINKS first; existing children untouched |
| LW9 | two LINKS lines | merged into the first (append, first label wins); the second deleted |
| LW10 | malformed LINKS line | authored write refused: "its LINKS line is malformed"; nothing written |
| LW11 | label ` Follow-up  of:` / 41 characters / `see (old)` | `Follow-up of` / refused (too long) / refused (character) |
| LW12 | CRLF note without a final newline; a task using a 4-space child indent | preserved; indent reused |
| LW13 | target in a unique-basename note / an ambiguous basename / `done/` | `[[note#^t]]` / `[[dir/note#^t]]` / `[[done/x_done#^t]]` |
| LW14 | the same input rendered by Rust and nav | byte-identical lines |

### LR — reconcile (mirror)

| # | Situation | Outcome |
| --- | --- | --- |
| LR1 | S → T in the same note; T has no mirror | `🪢 **LINKED FROM:** [[#^s]]` (`inserted`) |
| LR2 | labelled edge | `[[#^s]] (follow-up of)` |
| LR3 | sources in the same note, another note, and `done/` | one line sorted per LK20; the `done/` source as `[[done/…#^s]]` |
| LR4 | S has no `^id` | S gains a minted `^id` (no `[id::]`, no `[fresh::]`); T lists it; a `minted_relation_source_block_ids` row |
| LR5 | S needs a mint and S's note is quiet-deferred | S not listed this run; the next run mints and lists it; then zero changes |
| LR6 | T closed in an active note | mirror maintained |
| LR7 | T in `done/` or the previous daily note | never written |
| LR8 | S in `done/` / in the previous daily note | listed |
| LR9 | hand-added mirror entry with no edge / hand-deleted entry | removed / restored (`rewritten`) |
| LR10 | renamed note leaves the mirror unsorted | `canonicalized` |
| LR11 | delete every LINKED FROM line in a reconciled vault | one run rebuilds identical bytes; a second run makes zero changes |
| LR12 | malformed LINKED FROM under T | every LINKED FROM child of T untouched; warn |
| LR13 | S's LINKS malformed | existing entries naming S kept; S never newly added; warn |
| LR14 | LINKS entry unresolved / non-task / self | no entry; matching warning; LINKS untouched |
| LR15 | two LINKED FROM lines | first rewritten, the rest deleted (`deduplicated`) |
| LR16 | `relations.linked_from_lines: false`, then `true` | every LINKED FROM on writable tasks removed, no mints; then rebuilt |
| LR17 | invalid `relations.linked_from_lines` | behaves as `true`; stderr warning |
| LR18 | relation added / removed / relabelled between runs | only LINKED FROM lines and minted ids differ; an open source whose LINKS already carries a cancel label stays open (LR25); an open source whose LINKS already carries a complete label stays open (LR26) |
| LR25 | reconcile an open source whose LINKS carries a configured cancel label | status, checkbox, and `[cancelled::]` byte-identical; reconcile never cancels |
| LR26 | reconcile an open source whose LINKS carries a configured complete label | status, checkbox, and `[completion::]` byte-identical; reconcile never completes |
| LR19 | A → B and B → A | each lists the other |
| LR20 | `--dry-run -f json` | identical rows; nothing written; no mints persisted |
| LR21 | owner's note modified less than 2 s ago | edits deferred |
| LR22 | S archived by `bob task archive` | T's entry already rewritten to `[[done/…#^s]]` by link repair; reconcile keeps it unchanged |
| LR23 | S's note has a duplicate `^s` | S not listed; `duplicate_block_id` warning |
| LR24 | target is a `^prj` task | the `^prj` line gets the mirror like any task |
| LR27 | same-note dependency O→X plus plain O→X | reconcile drops the plain entry and reports `source_waits_on_target` |
| LR28 | cross-note dependency O→X plus reverse plain X→O | reconcile drops X's entry and reports `target_waits_on_source` |
| LR29 | plain and labelled entries share a dependency-joined pair | plain entry drops; labelled relation stays byte-identical |
| LR30 | the absorbed plain entry is the only LINKS entry | the LINKS line is deleted and T's LINKED FROM is removed in the same pass |
| LR31 | duplicate IDs, malformed Depends-On or LINKS, unresolved or uncertain target, or a quiet-deferred note | leave the affected plain entry untouched |
| LR32 | closed owner, previous daily owner, or `done/` owner | leave the overlap untouched |
| LR33 | dependency evidence is in an archived note | active writable plain entry still folds |
| LR34 | `relations.linked_from_lines: false` | skip the fold and leave LINKS unchanged |
| LR35 | dry-run then apply | whole JSON matches apart from `dry_run`, `applied_files`, and `recovery_directory`; the next dry-run is clean |

### LX — capture execution

| # | Draft or situation | Outcome |
| --- | --- | --- |
| LX1 | `Fix retries ~bob_done:capture-star\|"follow-up of"` | new N with `🪢 **LINKS:** follow-up of [[done/bob_done#^capture-star]]`; `mirror_skipped` `archived_target`; N not minted for a mirror |
| LX2 | `Write outline ~~sase_blog:prj\|"next step"` | `sase_blog`'s `^prj` LINKS gains `next step [[mac_inbox#^write-outline]]`; N minted; N born with `🪢 **LINKED FROM:** [[sase_blog#^prj]] (next step)` |
| LX3 | `@bob+fix-retries ~sase:retry-design\|see`, then a rerun, then a new label | mirror updated in the same batch; rerun `unchanged`; new label `relabeled` |
| LX4 | `Ask plumber &job:parts ~job:cleanup` | `&` blocks as today; `~` changes no status |
| LX5 | `N ~T`, T in an active note (today's daily note included) | T's mirror written in the same batch; N minted |
| LX6 | kill switch off | no mirror and no source mint; `~~` still mints N |
| LX7 | `~~` target in a daily note, `done/`, `_templates`, or fenced code | refused; vault byte-identical |
| LX8 | self target, non-task target, missing block id | refused with a teaching error |
| LX9 | S's LINKS line malformed | refused; vault byte-identical |
| LX10 | T's LINKED FROM malformed | capture succeeds; `mirror_skipped` `malformed_line` and a warning |
| LX11 | `x ~job:cleanup` | `operator_relation_error` |
| LX12 | any LX vector, dry run vs live | identical JSON apart from `dry_run` |
| LX13 | any relation capture | no `[fresh::]`, lane, status, or Pomodoro change on S or T, except a [§17](#17-cancel-labels) cancel-label commit or a [§18](#18-complete-labels) complete-label commit |
| LX14 | `N ~T1 ~T2 ~T1` / `N ~T1\|a ~T1\|b` | T1 then T2, duplicate no-op / refused |
| LX15 | `N ~T ~~T` | two independent edges |
| LX16 | a same-note S and T | both edits composed against staged text; one write of the note |
| LX17 | an existing dependent has a plain link to its prerequisite; capture `&T` | dependency and BLOCKS mirror land; plain LINKS and generated LINKED FROM are removed; `absorbed_plain_links[]` reports `source_waits_on_target` |
| LX18 | `*T` adds the captured task as T's prerequisite, while T has a plain link to it | plain LINKS and its generated mirror are removed; the row reports `source_waits_on_target` |
| LX19 | `@S ~T`, where either task already depends on the other | unchanged relation row with `subsumed_by: "dependency"`; one `plain_link_subsumed_by_dependency` warning; no LINK is written |
| LX20 | `@S ~T\|see` where a dependency joins S and T | labelled relation is written alongside the dependency |
| LX21 | `@S &T ~T` in one item | `dependency_and_plain_link`; no files change |
| LX22 | two items: `@S ~T`, then `@S &T` | the later dependency absorbs the earlier staged plain link and reports it |
| LX23 | two items: `@S &T`, then `@S ~T` | the later relation is a no-op with `subsumed_by: "dependency"` |
| LX24 | an existing dependency and a stale plain link already overlap; capture adds that dependency again | existing overlap is healed and reported |
| LX25 | dependency absorption in dry-run and live capture | identical additive JSON apart from `dry_run`; human output reports `would replace` / `replaced the link to` |

### LP — capture parse

| # | Draft | Reading |
| --- | --- | --- |
| LP1 | `Fix it ~work:foo` / `~work:foo Fix it` / `@cash ~work:foo Fix it` | relation `to` (trailing / leading / past `@cash`) |
| LP2 | `Fix it ~~work:foo` | relation `from` |
| LP3 | `Fix ~work:foo now` | literal (mid-line) |
| LP4 | `Plan trip ~5m`, `~2h`, `~5pm`, `Clean ~/Downloads` | literal |
| LP5 | `Read ~~old~~ notes`, `Read ~~old~~` | literal (strike guard) |
| LP6 | `Fix it ~`, `Fix it ~~`, `Fix it ~wo`, `Fix it ~work:` | need `relation_target` |
| LP7 | `Fix it ~work:foo\|see`, `Fix it ~work:foo\|"follow up of"` | label spans and label |
| LP8 | `Fix it ~work:foo\|`, `Fix it ~work:foo\|"follow up` | need `relation_label` |
| LP9 | `Fix it ~work:foo\|"a (b)"` | invalid label with a teaching message |
| LP10 | `Fix it \~work:foo` | literal `~work:foo` |
| LP11 | `=~2`, `x~1` / `x~~1`, `=~~2` | unchanged drop lists / error "use one `~` list" |
| LP12 | `~work:foo` alone | need `dependency_target` |
| LP13 | `x ~work:foo` | `operator_relation_error` |
| LP14 | `Fix ~~~work:foo` | invalid |
| LP15 | `` Fix `~work:foo` ``, `Fix [[~work:foo]]` | never scanned |
| LP16 | `Meet ~noon` | need `relation_target`; submit refuses with the `\~` teaching error |
| LP17 | `@bob+fix ~sase:retry` | mode `task_dependency`; no task text needed |
| LP18 | any draft without `~` | byte-identical JSON (no `relation_grammar`) |

### LD — double-pipe one-off labels

The executable cases live in `tests/fixtures/relation_labels/vectors.json`
(`grammar`, `rust_only`).

| # | Draft | Reading |
| --- | --- | --- |
| LD1 | `Fix trip ~tasks:target\|see` | complete, `hidden: false`, separator `[22, 23)` |
| LD2 | `Fix trip ~tasks:target\|\|see` | complete, `hidden: true`, separator `[22, 24)` |
| LD3 | `Fix trip ~~tasks:source\|\|see` | complete `from`, `hidden: true` |
| LD4 | `Fix trip ~tasks:target\|\|"follow-up of"` | quoted label, `hidden: true` |
| LD5 | `Fix trip ~tasks:target\|"follow-up of"` | quoted label, `hidden: false` |
| LD6 | `Fix trip ~tasks:target\|\|` | need `relation_label`, partial hides |
| LD7 | `Fix trip ~tasks:target\|` | need `relation_label` |
| LD8 | `Fix trip ~tasks:target\|\|\|see` | invalid: `use \|\| to hide a label, \| to name one` |
| LD9 | `Fix trip ~tasks:target\|\|\|` | invalid: same teaching error |
| LD10 | `Fix 🪢 trip ~work:foo\|\|see` | byte offsets past multibyte text |
| LD11 | `a \|\| b` | never scanned |
| LD12 | `Fix ~tasks:target \|\|` | complete unlabelled until the rewrite glues ` \|\|` |
| LD13 | `Fix trip ~tasks:target\|\|"open` | open quote, partial hides |

### LG — Obsidian gestures

| # | Gesture | Outcome |
| --- | --- | --- |
| LG1 | Links stage ↵ on a same-note T | If S lacks `^block-id`, New block ID is pre-filled with the SB mint; ↵ writes S's LINKS, T's mirror, and S's mint in one transaction; one Ctrl+Z undoes all |
| LG2 | cross-note T / the follow-up finds T changed | S commits, then T's mirror follows / S stands, suffix `· 🪢 LINKED FROM not updated` |
| LG3 | ⌃↵ then a label / an empty label | labelled entry / plain entry |
| LG4 | CURRENT ↵ / ⌃↵ | unlink with the mirror entry removed / relabel in place |
| LG5 | id-less T | block-ID prompt; Escape writes and mints nothing |
| LG6 | closed T / archived T | allowed / allowed, no mirror, suffix `· archived: shown live only` |
| LG7 | Linked-from stage ↵ on S | If S lacks `^block-id`, New block ID is pre-filled with the SB mint; ↵ writes S's LINKS and this task's mirror |
| LG8 | Space on a LINKS / LINKED FROM line | the owner's Links / Linked-from stage |
| LG9 | Ctrl+D on the Links to / Linked from row | every link and its mirror entries removed / refused |
| LG10 | hand edit adds / removes / relabels a LINKS entry, cursor leaves | mirrors follow; Ctrl+Z re-fires the mirror |
| LG11 | hand edit confined to LINKED FROM | notice once; no edge change |
| LG12 | `3 Ctrl+Shift+L`, choose T with a label | four sources each gain one labelled entry |
| LG13 | any relation gesture on an inbox task or a `]s` landing | no stamp, lane change, inbox routing, or walk advance, except a [§17](#17-cancel-labels) cancel of the landed source or a [§18](#18-complete-labels) complete of the landed source |
| LG14 | kill switch off | no mirror writes, no source mints, and no mint-confirm prompt |
| LG15 | Tab marks two targets, then ↵ | both linked in one gesture and one notice |
| LG16 | `~` typed anywhere in a Links / Linked-from filter | the stage flips direction in place; filter text and caret kept, the `~` never typed, marks cleared; a counted session refuses the flip to Linked from with "Linked from needs a single task" |
| LG17 | Links / Linked-from stage query that a Blocked task matches best | the Blocked row ranks by score inside RESULTS; the stage never shows a BLOCKED section; equal scores order In Progress, Next, then Ready and Blocked together |
| LG18 | Ctrl+Shift+L / Ctrl+Shift+Alt+L on a dedicated Task Link bullet | opens the linked task's Links / Linked-from stage in its own note, for open or closed targets |
| LG19 | the same gesture on a read-only linked task (`done/` or the previous daily note) | refused before the linked note is focused |
| LG20 | `N Ctrl+Shift+L` on Task Links | opens the first resolved linked task's Links stage and reports that it opened the first of N linked tasks |
| LG21 | Ctrl+Shift+L / Ctrl+Shift+Alt+L on a Depends-On or BLOCKS line | opens the owner's Links / Linked-from stage |
| LG22 | Ctrl+Shift+B / Ctrl+Shift+Alt+B on a LINKS / LINKED FROM line | opens the owner's Depends on / Blocks stage |
| LG23 | ⇧↵ in a Links / Linked-from stage | no-op: nothing links, unlinks, or opens |
| LG24 | Links stage query whose best match is closed | Open shows only open RESULTS or the zero-match copy; `⌘X` / `Ctrl+X` shows the closed match without merging it into Open |
| LG25 | a Links query matches an Event Task in a daily note | it ranks in RESULTS as `HHMM-HHMM Title`, and ↵ links it with the cross-note mirror follow-up |
| LG26 | a daily-note task that is not an Event Task (`^gtd`, ledger rows) | never listed |
| LG27 | ↵ on an Event Task in the previous daily note | linked with no mirror, plus the suffix `· previous daily note: 🪢 LINKED FROM follows after rollover`; an id-less row is disabled |
| LG28 | empty filter or equal scores | closed Event Tasks outside the owner's note are not listed; equal-score Event Tasks list newest day first |
| LG29 | Linked-from stage | never offers a daily-note source |
| LG30 | `⌃B` in any relationship stage | sets the highlighted pair to owner-waits through `applyTieChange`, absorbing plain links both ways and reversing an opposite dependency |
| LG31 | ↵ on a ⇄ Links / Linked-from row | arms first with an amber `⚠ Removes the dependency · "X" becomes Ready — ↵ again · esc keeps it` banner and an `↵ again to confirm` footer; the second ↵ commits, while moving the selection, editing the query, pressing Esc, or entering a stage disarms it |
| LG32 | relation-label stage while a dependency ties the pair | the "Plain link (no relation)" row and any relabel-to-empty are disabled with `A dependency ties them · ⌃L makes it a plain link`; relabelling an empty entry to a labelled one never restores a released dependency |
| LG33 | Links to, Linked from, labelled ⌃↵, Tab-marked, counted `N<Ctrl+Shift+L>`, merge/move, or `⌃L`/`⌃⇧L` on an id-less source | New block ID stage pre-filled with the SB mint; subtitle names the 🪢 LINKED FROM link and the source's note/line; input starts selected |
| LG34 | ↵ on that pre-filled prompt | the chosen id, LINKS edit, and same-note mirror land in one transaction; one Ctrl+Z restores all of it (LG1) |
| LG35 | Esc, q, or Ctrl+[ at the mint-confirm prompt, or closing the modal | nothing written: no LINKS edit, no target preparation, no mirror, no stamp; no error notice |
| LG36 | Fresh `l` / `⇧L` stage or direction flip | each fresh stage starts Open; `~` / `=` keeps Closed, the filter, and caret across a direction flip |
| LG37 | CURRENT already links to a closed task | it stays in CURRENT in both scopes; toggling selects the first RESULTS candidate and never lands on CURRENT |
| LG38 | Highlight filter text, then press `⌘X` / `Ctrl+X`; repeat with a collapsed caret | a selection uses native Cut and does not toggle; a collapsed caret toggles Open ⇄ Closed; repeat and IME events do nothing |
| LG39 | Mark an Open result, toggle Closed, mark a closed result, press `↵` | both marks apply in one batch and toggling disarms any armed single-row `⇄` confirm |
| LG40 | Linked from Closed | only editable closed tasks in living notes appear; `done/` archives and daily-note sources are omitted |
| LG41 | Empty filter in Closed scope | newest close date and minute lead, undated rows trail, hidden rows come last, and LG28 still omits external closed Event Tasks |

### LC — chips

| # | Situation | Render |
| --- | --- | --- |
| LC1 | one unlabelled open target | `🪢 links to → (○ T)` |
| LC2 | labelled target | pill `follow-up of`, then `→ (○ T)` |
| LC3 | closed / archived target | dimmed `✓` (never struck) / plus `↗ bob_done` |
| LC4 | unresolvable target | dashed `⚠ ^id not found` |
| LC5 | LINKED FROM with label `merged into` | `merged from (✕ S)` |
| LC6 | LINKED FROM with an unknown label `see` | `(○ S) · see → this` |
| LC7 | a live edge missing from stored text | appended in canonical order |
| LC8 | a stored entry that is no longer live | dashed; refresh tooltip; not counted |
| LC9 | four closed sources | `✓×4`; click expands |
| LC10 | labels present | one entry per visual row; line height unchanged |
| LC11 | nav api present / absent | ＋ and × controls per §10 / navigation only |
| LC12 | `toggle-dependency-chips` | toggles both relation rows with the dependency rows |
| LC13 | malformed or not-a-line row | no chips |
| LC14 | an entry typed in the editor before save | the target's chip row updates in the same session |
| LC15 | LINKS and a distinct text mention in a saved conflict copy | neither source appears in live relation chips after scan, update, create, or editor overlay |

## 16. Label vocabulary

Rules RV1–RV11 are shipped.

### RV1 Words

- **Relation label** (contracts, CLI, JSON, code) is the optional text
  on a LINKS entry. The UI mostly says **relation**.
- **Description**: the one sentence saying what a label means
  ([RV11](#rv11-describing-a-label)). On a label row the JSON field is
  `description`. On a row about a task that word already means the
  task's text, so a label's sentence is `label_description` there.
  Never call the label itself a description.
- **Hide / Unhide / Show hidden.** Never "disable":
  `disabled_reason` already means "cannot be inserted", and a hidden
  label can still be inserted.
- **One-off**: a label created hidden (`||`). Wording that is never
  suggested again, not an expiring link. Relations are history.
- **Naming in code:** `relation_labels` (Rust module),
  `RelationLabel*` (Swift), `api.relationLabels` (JS).

### RV2 Key, catalog, and display spelling

- **Key.** `relation_label_key(label)` applies the writer
  normalization (trim, collapse whitespace runs, strip one trailing
  `:`) and then Unicode `to_lowercase`. This one function feeds the
  catalog, the typed-row match, the journal, rename, and, through
  vectors, the JS mirror. No NFC or other new equivalence.
- **Catalog.** One row per key, counting every accepted LINKS entry
  with that label: open, closed, `done/`, daily notes, nested
  projects, and references. The walk visits every `.md` in sorted
  path order (the dependency discover set, `done/` included),
  byte-prefilters for `**LINKS`, then parses direct children of
  `#task` lines with `task_relations::parse::links_children_of`.
  Malformed lines are skipped with a bounded warning. Completion
  tolerates them; rename refuses them. Never calls
  `capture_dependency_tasks::discover`.
  Parsed note rows use the machine-local bob-cli cache and per-file
  modification-time and size fingerprints. The full snapshot is reused
  for up to 60 seconds; a cache miss checks changed, new, and deleted
  notes, and successful `bob capture` writes invalidate it immediately.
  `bob capture` and `bob task relate` walk the vault anyway, so they always
  check, and they rebuild the catalog only when a note has changed.
  Every full rescan that stores also prunes the cache directory: vanished-vault
  and stale-version files go, stale atomic-write `.tmp` files go, and
  unparseable or unrelated files stay.
- **Display spelling.** The most-used spelling of the key, with ties
  going to the first seen. `spellings[]` lists every spelling with
  its count, so case drift is visible.
- **Inverse.** The §10 display-only named pairs plus the
  `‹participle› by` rule, matched case-insensitively and never stored
  (`task_relations::label::inverse_phrase`).
- **Unused labels.** A label with no links is listed (count 0, the
  journal's stored name) only when it is hidden or described. A hidden
  one can then be found and unhidden, and a described one can be picked
  for its first link. A label the journal only remembers unhiding is
  not listed, so undoing that unhide takes
  `bob relations hide LABEL --allow-unused`.

### RV3 Preferences journal

- **Location:** `.bob/relations/<host>.jsonl`, one append-only file
  per host. The host label is the vault-sync host label.
- **Events (`v: 1`):** `relation_label.hide` (`key`, `name`),
  `relation_label.unhide` (`key`, `name`), `relation_label.describe`
  (`key`, `name`, `description`), and `relation_label.rename` (`from`,
  `to`, `from_name`, `to_name`, `reversed?`), each with `v`, `ts`,
  `host`, and `via`. Only `rename --reverse` writes `reversed: true`.
- **Fold:** the theme rule, over the shared
  `pref_journal` module: read every `*.jsonl`, skip malformed lines
  with a bounded warning, sort by `(ts instant, host, path, line)`,
  last writer wins per key, and a rename moves the source key's
  explicit hidden state unless the target already has some. Events after
  a rename on the old key apply to the old key.
- **A label's sentence folds beside its hidden state.** Describing a
  label is not explicit state, so it never blocks a rename from moving
  the hidden flag.

  | Event | Effect on the sentence |
  | --- | --- |
  | describe | Sets it |
  | hide, unhide | None |
  | rename A → B | A's is always cleared; B receives it unless B has one |
  | rename A → B, `reversed` | A's is cleared and never moved: its direction is now wrong |
  | rename A → A (spelling only, or a pure reversal) | Kept |

- **Malformed descriptions.** A describe event with a missing, blank, or
  non-text `description` is a malformed line. Readers accept any length;
  only the writer enforces the limit. A bob older than the event skips it
  as malformed and loses nothing else.
- **Writers:** bob only. Appends happen under `bob_sync.lock` with a
  3 s wait (busy gives `lock_busy`), one `O_APPEND` write per event,
  and the directory is created on first use.
- **Vault allowlist:** `!/.bob/relations/*.jsonl` in `.gitignore`,
  and `.bob/relations/*.jsonl merge=union` in `.gitattributes`.

### RV4 What hiding means

- **Hiding removes a label from suggestions only.** Card rows, the
  Obsidian stage, `relations list` defaults, and shell completion.
  LINKS text, LINKED FROM mirrors, chips, counts, and typed use are
  unchanged. The twin of `theme-hide-is-recent-only`.
- **Using a hidden label never unhides it.** Typing its exact name
  still works and is flagged `hidden`.
- **No silent state.** Nothing auto-hides. A hide is always an
  explicit Ctrl+D, `bob relations hide`, or `||`.

### RV5 The relation card

Shipped in Bob Mac Capture and the Obsidian relation-label stage.
Ctrl+N/P navigate without touching the query, Tab accepts or
completes the top match, selection is by key, Ctrl+D hides what
Return would insert, Ctrl+H toggles the Hidden section, and Ctrl+R
renames everywhere.

### RV6 Capture grammar: `||`

`~note:id||label` stores the plain label and, once the capture
succeeds, hides it from suggestions. The `||` spelling covers `~~`
targets and `"multi word"` labels; an empty `||` is an incomplete
`relation_label` need; `|||` is a teaching error. The stored Markdown
is identical to the `|` form, and ` ||` glues the way ` |` glues.
Warn, never block: the hide lands only after the notes commit succeeds
(a dry run or a failed capture leaves no trace), one event per key in
a multi-item draft, counts from the pre-capture catalog, and a failed
append warns with the retry command while the capture succeeds.
Hiding a visible existing label carries an amber warning with the link
count; an already-hidden label writes no event. Shell examples quote
the draft, so the shell never sees `||`.

### RV7 Contracts

Every `schema_version` stays 1; JSON grows additively.

- **`bob relations`**: a group in **Tasks and projects**, between
  `projects` and `task`. Its membership rule is "the
  relation-label vocabulary" (the `bob types` precedent: a catalog
  noun whose `rename` also rewrites notes). A bare group runs the
  read-only `list`. Describe, hide, and unhide do not rewrite task
  lines, so they stay out of `bob task`, and nothing goes under
  `bob capture`.

  ```text
  bob relations [list] [-a/--all] [-f/--format human|json] [-H/--hidden] [-n/--limit N] [-q/--query Q]
  bob relations describe LABEL DESCRIPTION [-f/--format human|json]
  bob relations hide LABEL…   [-f/--format human|json] [--allow-unused]
  bob relations rename OLD NEW [-d/--dry-run] [-f/--format human|json] [-m/--merge] [-o/--offline] [-r/--reverse]
  bob relations unhide LABEL… [-f/--format human|json]
  ```

  Hidden internal arguments: `--via CLIENT` (default `bob-cli`) on
  every writer, and `--allow-unused` on `hide`. Clients that hide a
  label they just wrote, before bob can see it on disk, pass
  `--allow-unused`. `-r/--reverse` reverses every OLD link;
  see [RV10](#rv10-reversing-a-label).

- **Human list** (mint relation accent on a TTY, dim counts and
  descriptions; still readable with `NO_COLOR`):

  ```text
  RELATIONS  3 labels · 6 links · 1 hidden · 1 undescribed
    inspired by   3 links     ⇄ inspires
      The idea came from the other task; neither one waits on the other.
    see           2 links
      no description yet
    duplicate of  1 link     ⇄ duplicated by     ◌ hidden   (with -a)
  ```

  Each label's sentence sits on the line below it. `undescribed` counts
  every visible label that is used or has a configured effect and still
  has no sentence, listed or not. Hidden labels need none.

  With `relations.cancel_labels` configured the header gains
  `· N cancel`, cancel rows read `N links     ⊘ cancels source`, and
  `-a` lists zero-use configured labels with `configured: true`.
  With `relations.complete_labels` configured the header gains
  `· N complete`, complete rows read `✓ completes source`, and `-a`
  lists zero-use configured labels with `configured: true`.
  A [close-after label](#25-close-after-labels) reads `✓ completes later`.
  It counts as configured even before its first use.
  A cancel or complete label whose policy is `dependents: move` adds
  `⛓ moves dependents` on the row (`⊘ cancels source · ⛓ moves dependents`
  / `✓ completes source · ⛓ moves dependents`) and the header gains
  `· N move` when at least one such label is configured.

- **JSON list:**
  `{schema_version, ok, counts:{labels, links, hidden, undescribed},
  labels:[{key, name, count, hidden, inverse, spellings,
  replacement, hide_replacement, description?, undescribed?,
  cancels_source?, completes_source?, moves_dependents?, configured?}],
  renamed_reappeared, warnings, cancel_labels?, complete_labels?,
  moving_labels?}`.
  `cancels_source` / `completes_source` are true on configured effect
  rows; `moves_dependents` is true only on a cancel or complete label
  with `dependents: move`; `configured` marks a label that has an effect
  and no links, including one listed because it is described or hidden;
  false fields are omitted.
  `description` is the label's sentence, and `undescribed: true` marks a
  visible, used or configured label without one. A row with neither
  field, on a visible label, came from an older bob.
  The configured counts are omitted when zero. `moving_labels` counts
  those moving cancel and complete labels.
  `renamed_reappeared` reports an OLD label that has links again after its
  rename; it reports the row and never rewrites the new use.
- **`bob relations describe`** emits
  `{schema_version, ok, label, key, description, previous_description?,
  via, warnings}`. `previous_description` is present when it replaced a
  sentence.
- **Writers** emit `{schema_version, ok, …}`. Human hide output reads:
  `🪢 Hid “implements” from relation suggestions · 2 links keep their
  label · undo: bob relations unhide implements`.
- **Refusal codes:** `unknown_label`, `invalid_label`,
  `invalid_description`, `reserved_label`, `unchanged`,
  `label_exists`, `malformed_links_line`, `lock_busy`, `dirty_paths`,
  `not_a_worktree`, `vault_mismatch`, `sync_failed`, `verify_failed`, and
  `stale_note`.
- **`capture-complete` `relation_label`**: rows come from the fast relation-label
  catalog, use canonical keys and display spelling, include inverse phrases and
  counts, omit hidden rows, expose exact typed matches (including hidden state),
  and return `hidden_count`. zsh describes each row as `N links`. Every row
  and the typed row carry `hide_replacement` (always the `||` form);
  a `||` probe keeps its pipe count in `replacement` and gains
  `one_off: true`; the response carries `hidden_count` (present, possibly 0)
  in this context. A row whose key is a configured cancel label carries
  `cancels_source: true`; zero-use configured labels appear as a trailing
  `configured: true` overlay that respects hiding. A described label with no
  links has a row of its own and keeps `configured: true`. zsh describes a cancel
  row as `N links · cancels source`, and a moving cancel or complete row
  as `N links · cancels source · moves dependents` /
  `N links · completes source · moves dependents`. The response gains `relation_cancel`
  (`source`, `verdict`, `message`, `hint?`) when a cancel label is
  configured. A cancel-label row for a recurring or new-task source is
  disabled with the CL6 reason.

  Each row carries `description` or `undescribed: true` by the same rule as
  `relations list`, and zsh puts the sentence last. The typed row adds two
  fields when its label is New ([RV11](#rv11-describing-a-label)), whatever
  the pipe count:

  - `needs_description: true`: ask what the label means before linking,
    unless the label is one-off.
  - `did_you_mean`: `{label, key, replacement, hide_replacement, reason,
    flips_direction?}`, the closest existing label, when there is one.
    `reason` is `inverse`, `start`, or `near`. `replacement` keeps the
    probe's pipe count. `flips_direction: true` means the link must also
    change between `~` and `~~`; swapping only the word would point it the
    wrong way. A label this link's source refuses is not offered.
- **`capture` / `--dry-run`**, per item: `relation_label_hides[]`
  (`{label, key, existing_count, was_hidden, action: hide|already_hidden}`;
  pre-capture counts; one entry per distinct hidden label key, omitted when
  empty). Hiding a visible existing label also adds a `warnings[]` object
  (`{code: "hides_existing_relation_label", label, count, message}`) with a
  bob-authored message that clients render without computing the count, and
  a human `🪢 hides "label" from suggestions (N links)` line. A failed
  journal append adds `{code: "relation_label_hide_failed", message}` with
  the exact retry command; the capture still succeeds. A dry run previews
  all of this and writes nothing. `relation_updates[]` carries
  `label_description`, the sentence for `label`, when there is one. A typed
  label without a sentence adds a warning, and a new one refuses the capture
  ([RV11](#rv11-describing-a-label)). `bob task relate` follows the same
  rules.
- **Cancel labels** ([§17](#17-cancel-labels)): additive
  `cancels_source` / `configured` row flags, `relation_cancel`,
  `relation_cancels[]`, `cancel_effect`, and the
  `relation_cancelled_source` warning. The `capture`, `capture-parse`,
  `capture-complete`, and `relations list` fields are implemented.
- **Complete labels** ([§18](#18-complete-labels)): additive
  `completes_source` / `configured` row flags, `relation_complete`,
  `relation_completes[]`, `complete_effect`, and the
  `relation_completed_source` warning. Fields are omitted when they
  do not apply. See CP7.
- **Moving dependents** ([§23](#23-moving-dependents)): additive
  `moves_dependents` on relation-label rows and spans, top-level
  `moving_labels`, `dependents_estimate` on `relation_cancel` /
  `relation_complete`, and `dependents` on `relation_cancels[]` /
  `relation_completes[]`. See MD7. Fields are omitted when they do
  not apply.

### RV8 The rename transaction

`bob relations rename OLD NEW` uses one previewed transaction and one
revertable commit (`bob relations rename: OLD → NEW`). It scans every
`.md` note in the RV2 scope, including `done/` and the previous daily
note, and rewrites only matching label spans on accepted LINKS and
LINKED FROM lines. A malformed matching line or unreadable note refuses
the plan rather than under-covering it. Case-only renames unify spelling;
an unchanged spelling refuses; a NEW label that is linked or hidden
requires `--merge`. A visible NEW label with no links is a free target,
described or not. Merge keeps every edge and its order. The source hidden
state moves to NEW unless NEW already has explicit state.

OLD's sentence moves to NEW unless NEW already has one. `description_note`
says which happened and quotes any sentence that is dropped, so it can be
put back. `needs_description: true` means NEW is visible and ends up
without a sentence; the note then prints the command that adds one.

The preview lists each file
and changed line, link and mirror counts (including `done/`), state and
inverse changes, and NEW's `replacement` and `hide_replacement` forms.
Renaming into or out of a cancel label never cancels; the preview warns
`“{label}” is a cancel label in config.yml — update
relations.cancel_labels`. Renaming into or out of a complete label
never completes ([§18](#18-complete-labels)); the preview warns
`“{label}” is a complete label in config.yml · a rename never completes anything — check relations.complete_labels`.
Renaming into or out of a close-after label warns
`“{label}” is a close-after label in config.yml — update relations.close_after_labels`.
A reversed rename ([RV10](#rv10-reversing-a-label)) never completes or
cancels either.

Before taking a lock, an online rename requires `-b/--bob-dir` and
`BOB_DIR` (default `~/bob`) to resolve to the same directory. A mismatch or
unresolved path refuses without syncing either vault. Previews and offline
writes do not require this match; symlink aliases work.

| Refusal | Meaning | Recovery |
| --- | --- | --- |
| `unknown_label` | OLD is absent from the current catalog | Choose a listed label |
| `invalid_label` | OLD or NEW fails the writer label rules | Use a valid 1–40 character label |
| `unchanged` | The requested spelling makes no change | Choose a different NEW spelling |
| `label_exists` | NEW is another label that is linked or hidden | Review the preview with `--merge` |
| `malformed_links_line` | A matching relation line is malformed or a note cannot be read | Repair access or the line, then retry |
| `dirty_paths` | An offline target note has uncommitted changes | Commit or restore those paths |
| `stale_note` | A target changed after planning | Re-run to preview the latest contents |
| `verify_failed` | Rescan found a mismatch; the transaction restores its before-images | Inspect the reported note, then retry |
| `recovery_pending` | An interrupted rewrite is pending; a file holds neither the before- nor the after-image | Run `bob vault-sync` on this host to recover, then retry |
| `lock_busy` | Another vault maintenance run holds the lock | Wait for it to finish |
| `not_a_worktree` | The vault is not a Git worktree | Open or initialize the vault worktree |
| `vault_mismatch` | The selected vault differs from `BOB_DIR`, or a path cannot be resolved | Set `BOB_DIR` to the selected vault, or use `--offline` |
| `sync_failed` | Pre-sync failed or conflicted | Resolve sync, or intentionally use `--offline` |

Undo a successful rename with `git revert <rename-commit>`; the commit
contains the note-span rewrites and the journal event. No live-vault
rename is part of acceptance.

Interrupted rewrites recover on their own: every transaction persists a
crash intent (before-images, trash destinations, and the expected commit)
before the first write. The next vault rewrite — or `bob vault-sync`, in
its pre-cycle — rolls the intent back to the before-images, removes
created files, and moves trashed files back, reporting one warning. When
a file holds neither image (edited after the crash), the run refuses with
`recovery_pending` and names the manifest and the diverged paths instead
of committing half a rewrite.

### RV9 Obsidian

Shipped. One ranker
and one key shared through byte-for-byte vectors, a read-only
journal fold, `api.relationLabels` v1 with desktop-only
describe/hide/unhide/rename writes through bob, and the nav relation-label
stage with the card's keys and copy.

### RV10 Reversing a label

*Status: shipped.*

`bob relations rename OLD NEW -r/--reverse` moves every accepted LINKS
entry `S —OLD→ T` to `T —NEW→ S` in one previewed transaction and one
revertable commit.

**Meaning.** For each accepted OLD entry:

1. Remove the entry from S's LINKS line. Delete the line when it
   empties, and keep the order of the remaining entries.
2. Append `NEW [[canonical link to S]]` to T's LINKS line, creating
   the line in its §4 slot. The link uses §5's `canonical_link`, so
   `done/` keeps `[[done/…#^id]]`.
3. Rewrite the LINKED FROM mirrors of S and T to the §6 projection.
   Only writable notes get mirrors. `linked_from_lines: false` writes
   none.

**Scope and transaction.** These are RV8's: every note in the RV2
scope (`done/` and the previous daily note included); pre-sync, the
lock, the `vault_mismatch` check, `stale_note`, and verify by rescan;
one `relation_label.rename` journal event with `reversed: true` (hidden
state moves); one commit,
`bob relations rename: OLD → NEW (reversed)`, undone by
`git revert`.

LR7 grows one clause: a reversed rename may move an edge's entry
between the two ends' LINKS lines, including in `done/`. It still
never changes a status, a field, or another byte.

NEW may equal OLD under `--reverse`, which is a pure reversal of a
symmetric label. A NEW label that is linked or hidden still needs
`-m/--merge`.

**The sentence does not move.** Every link now points the other way, so
OLD's sentence would describe the wrong direction. It is dropped and
quoted in `description_note`. NEW keeps a sentence it already has;
otherwise the preview prints the `bob relations describe` command to run.
A pure reversal keeps the sentence.

**Collisions.**

- If T already links S with NEW's key, merge: drop S's entry and
  report `merged`.
- If T already links S with another label, refuse `reverse_conflict`
  and list each pair.

**Refusals added.**

| Refusal | Meaning | Recovery |
| --- | --- | --- |
| `reverse_conflict` | T already links S with a different label | Relabel or unlink the existing edge, then retry |
| `unresolved_target` | An OLD entry does not resolve to a `#task` | Repair the link, then retry |
| `source_needs_block_id` | S has no id and lives in `done/` or the previous daily note | Mint an id on a writable S (the same transaction does this silently) or repair the archived source |

**Never completes or cancels**, even when NEW is a closing label. When
NEW is configured, the preview adds a muted
`stay open  {k} new sources keep their status — a rename never closes`
row listing them.

**Output.**

- The human preview groups moves by source note, with mint, mirror,
  merge, and status counts.
- JSON adds `reversed: true`,
  `moves[]: {source: {path, line, block_id, text}, target: {path, line, block_id, text}, from_label, to_label, action: "moved"|"merged"}`,
  and `minted_block_ids[]`.

Help lists `-r/--reverse` alphabetically after `-o/--offline`. The
flag is a new option; it is not a contract break.

### RV11 Describing a label

A description is one sentence saying what a label means. It exists so the
right label is easy to pick; it never changes what bob does.

```text
bob relations describe LABEL DESCRIPTION [-b/--bob-dir DIR] [-f/--format human|json]
```

**Writing one.** Write from the side of the task that holds the link:
"it" is that task, and the other one is "the other task". Say what the
label means, not what bob does with it. Effects live in `config.yml` and
can change, so bob shows them separately.

- One line of plain text. Whitespace collapses. Blank text, control
  characters, and more than 140 characters refuse with
  `invalid_description`. More than 100 succeeds with a hint to shorten it.
  Lengths count Unicode code points.
- Describing a label again replaces its sentence and reports the old one.
  Repeating the same sentence refuses with `unchanged`.
- A label can be described before its first use. It is then listed with
  no links.
- An inverse has no sentence of its own.
- `recurred from` and `recurred to` have fixed sentences, because only bob
  writes them. Describing either refuses with `reserved_label`.
- Text that starts with a dash goes after `--`.

```text
🪢 Described “builds on” · It starts from the other task's result.
```

**What bob knows about a label.** Checked in this order, so a described
label never needs the vault scan:

| Standing | Test |
| --- | --- |
| Fixed | `recurred from`, `recurred to` |
| Described | The journal has a sentence |
| Known | Hidden, has a configured effect (including close-after), or has at least one link |
| New | Anything else |

A visible Known label is `undescribed`. Standing never depends on whether
the label has a list row, because a described label has one before its first
link.

**Using a label without one.** A new label needs a sentence before its
first use. `bob capture`, its dry run, and `bob task relate` check each label
typed in a relation, a new project's task rows included:

| Standing | Result | Code |
| --- | --- | --- |
| Fixed or Described | Goes through | None |
| Known, hidden | Goes through | None |
| Known, visible | Goes through with one warning per batch | `relation_label_missing_description` |
| New | Refuses the whole batch and writes nothing | `relation_label_undescribed` |

The warning is `{code, label, message}`, after the warnings that say what
the labels did. Its message gives the `bob relations describe` command.

The refusal is about the first New label in typed order. Its message gives
both ways forward: the `bob relations describe` command, or using the label
once. That is `||` in a capture, and
`bob relations hide LABEL --allow-unused` for `bob task relate`, whose label
takes no pipes.

| Command | Exit | Refusal JSON |
| --- | --- | --- |
| `bob capture` | 2 | `{ok: false, error, code, label, item?, span?}` |
| `bob task relate` | 1 | `error {stage: "plan", code, message, details: {label}}` |

`item` is the one-based draft item, and `span` is the relation's
`{start, end}` byte range in the draft. Both are absent for a template row,
which is expanded text.

- A label typed with `||` anywhere in the draft is one-off for the whole
  draft, so it neither warns nor refuses.
- Missing evidence never blocks a link. When the journal or a note cannot be
  read and nothing else settles the label, it goes through with a plain
  warning that it could not be checked.
- Only typed relations are checked. Links written by hand,
  `bob task reconcile`, a recurring task's next occurrence, and meeting
  notes never warn or refuse.
- The journal is read once per batch. A label that the journal and the
  config cannot settle is looked up in the last scan. The vault is scanned
  again, at most once, only when a note has changed since.

**The closest existing label.** For a New label, bob can name at most one
listed label it may have meant. Hidden and fixed labels are never offered.
In order:

1. `inverse`: the two labels are inverses of each other, whichever one
   exists. The link must also flip direction, so this match carries
   `flips_direction: true`.
2. `start`: the typed text has three or more characters and begins the
   label.
3. `near`: the typed text is one edit away when it has 4–5 characters, or
   two when it has 6 or more. The fewest edits win. An edit inserts,
   deletes, or replaces one character.

Ties go to the most-used label, then to key order.

### Shared vectors

`tests/fixtures/relation_labels/vectors.json` is the single source.
Its `key`, `catalog`, `fold`, `listing`, `standing`, `closest`, `rank`,
`inverse`, and `grammar` (LD vectors) sections are consumed by Rust tests;
rename fold cases live in `fold`. In `listing`, `standing`, and `closest`,
`labels` gives link counts and `effects` the configured effect labels.
bob-plugins copies the file byte-for-byte.

Cancel-label bytes live in
`tests/fixtures/task_cancel/vectors.json` ([§17](#17-cancel-labels)).
Complete-label bytes live in
`tests/fixtures/relation_complete/vectors.json`
([§18](#18-complete-labels)). Mention occurrence bytes live in
`tests/fixtures/task_mentions/vectors.json`
([§19](#19-text-mentions)).

## 17. Cancel labels

A **cancel label** is a relation label listed in
`relations.cancel_labels`. Committing one through an explicit
relation gesture cancels the relation's **source** exactly as Task
Card Cancel would.

### CL1 The rule

*Status: implemented in capture and the nav relation writer.*

When an explicit relation gesture **adds** a cancel label to an open
task, or **relabels** one of its links **into** a cancel label, the
same gesture cancels that task (the relation's **source**) exactly as
Task Card Cancel would. Nothing else cancels because of a label, and
nothing ever reopens because of one.

**Explicit gestures** are capture `~` / `~~` (CLI and Mac), the nav
Links-to and Linked-from stages (`l` / `⇧L` → `⌃↵`), counted or
marked batches in those stages, and `bob task relate` ([§23 MD9](#md9-bob-task-relate)).

It **never** fires on: reconcile, `bob relations rename`, hand edits
of LINKS, agent edits, unlink, relabel *away* from a cancel label,
mirrors, vault sync, config changes, or an `Unchanged` re-add.

It **fires once, at commit.** It is never a state that reconcile
enforces. A reopened source stays open. Only a *new* explicit add or
relabel can cancel it again.

### CL2 Config

*Status: implemented; chezmoi enables `duplicate of` and `superseded by`,
both with `dependents: move` ([MD2](#md2-config)), and `obsoleted by`,
which frees dependents.*

The config lives in chezmoi `home/dot_config/bob/config.yml`. bob's
built-in default is `[]`.

```yaml
# Task relations (docs/task-relations.md in bob-cli).
relations:
  # linked_from_lines: true   # write 🪢 LINKED FROM mirrors (default)
  # Committing a link with one of these labels also cancels the task the label
  # is phrased from ("S duplicate of T" cancels S). Matched like relation
  # labels (case, spacing, trailing colon ignored). Empty cancels nothing.
  cancel_labels:
    - label: duplicate of
      dependents: move
    - label: superseded by
      dependents: move
    - label: obsoleted by
      dependents: free
  # Committing a link with one of these labels merges the task the label is
  # phrased from ("S merged into T" merges S into T). Matched like cancel
  # labels. Empty disables only the label trigger; `>` still merges and writes
  # "merged into". The first entry is the label `>` and `bob task merge` write.
  merge_labels:
    - merged into
```

- **Matching** uses `relation_label_key`. `Duplicate  Of:` matches;
  `duplicated by`, `supersedes`, and `dup of` do not. There is no
  substring or fuzzy matching.
- **Entries.** Each item is a label string or a mapping with a
  required `label`. A bare string means `dependents: free`. The flow
  style `- {label: superseded by, dependents: move}` is the same YAML.
  In `cancel_labels` and `complete_labels` only, the mapping may also
  have optional `dependents: free | move` (exact, lowercase). A bob
  older than the long-form parser skips any mapping with
  `expected a string`, so an outdated bob makes a long-form label
  link-only.
- **Choosing a label.** Use `superseded by` when T replaces S, so tasks
  waiting on S should wait on T; use `obsoleted by` when T makes S
  unnecessary, so those tasks are freed.
- **Parsing fails toward fewer effects, never toward a silent
  close-and-free.**
  - A missing key, `null`, or `[]` is a valid empty policy.
  - A non-sequence value warns
    `invalid relations.cancel_labels in <path>: expected a list of relation labels; cancelling nothing`
    and yields an empty set.
  - A bad mapping is skipped whole, with one warning that names the
    list, the 1-based index, and the reason:
    `invalid relations.{list}[{i}] in <path>: {reason}; skipping (link only)`.
    Bad means a missing or illegal `label` (`missing label`,
    `illegal label`); an unknown key (`unknown key "{key}"`); a
    `dependents` value other than exact `free` or `move`
    (`dependents must be free or move`); `dependents` on
    `merge_labels` or `successor_labels`
    (`dependents is not accepted on {list}`); or an entry that is
    neither a string nor a mapping (`expected a label string or mapping`).
    A skipped label only links: it must never close and free.
  - A string that is not a legal relation label (the writer's length
    and character rules in §3.2) warns and is skipped.
  - Duplicate keys in one list collapse and the first entry wins.
    Conflicting `dependents` values warn once:
    `relations.{list}: “{label}” lists dependents more than once in <path>; using the first ({policy})`.
  - A `cancel_labels` problem never becomes a `ConfigError`, and
    never changes `linked_from_lines`.
  See [§23 MD2](#md2-config) for the moving-label sample and the
  shared vectors.
- **Hide is not disable.** A hidden or `||` one-off cancel label
  still cancels when typed
  (`relation-label-hide-is-suggestions-only`). To turn the effect
  off, change the config.
- **Catalog overlay.** A configured cancel label appears in
  suggestions and in `bob relations list -a` even with zero uses. It
  is marked `configured`, ranks as a zero-use row, and is never
  boosted. Hidden still wins.
- **Host-wide YAML**, like `linked_from_lines`. It never goes in the
  per-host label journal, and bob never edits `config.yml`.
- **One effect per label.** A key
  listed in both `cancel_labels` and `complete_labels` closes nothing.
  bob drops it from **both** lists and warns once:
  `relations: “{label}” is in both cancel_labels and complete_labels in <path>; it closes nothing`.
  This is the only change to shipped cancel parsing, and it is
  reachable only through a misconfiguration. See
  [§18 CP2](#cp2-config).

### CL3 Which task is cancelled

*Status: implemented in capture and the nav relation writer.*

The source is always the task the label is phrased from: "S duplicate
of T" cancels S.

| Gesture | Source S (cancelled) | Target T (survives) |
| --- | --- | --- |
| Task Card `l` → `⌃↵` | task under the cursor | picked task |
| Task Card `⇧L` → `⌃↵` | **picked task**, possibly in another note | task under the cursor |
| Capture `@note+id ~t:id\|"duplicate of"` | routed existing task | picked task |
| Capture `New task ~~old:id\|"superseded by"` | **picked existing task** | the new task |
| Capture `New task ~old:id\|"duplicate of"` | — refused `relation_cancels_new_task` | — |
| Counted `N Ctrl+Shift+L` / marked rows | each source | one target (second Return if ≥2 cancels) |

### CL4 What one commit writes

*Status: the pure Rust cancel engine and the capture composition are
implemented.* Nav folds these writes into the source write.

Every step below is existing cancel behavior. The only new part is
composing them.

1. **S's note, one write.** The LINKS add or relabel, then `[-]` and
   an upserted `[cancelled:: today]` on S's task line, beside the
   `[closed_at::]` minute of the same clock read
   ([witness rule](task-instants.md#witness-rule)). "Today" is
   bob's configured day timezone in Rust, and nav's existing Task
   Card Cancel date in JS.
   - There is no new Cancel Log.
   - If S already keeps a `❌ CANCEL LOG`, prepend
     `*YYYY-MM-DD HH:MM* — 🪢 duplicate of [[T]]`, using the write-minute
     stamp from the same clock read whose date fills `[cancelled::]`. The
     link text matches the LINKS entry. This is nav's `fallbackReason`.
     Two cancel edges on one source in one commit join in authored order,
     separated by `·`, and share that stamp.
2. **T's LINKED FROM mirror.** The usual best-effort follow-up;
   reconcile stays the authority. `linked_from_lines: false` skips
   only this step.
3. **Today's daily note.** Prune S's links under **open** Pomodoros
   with Task Card Cancel's immediate semantics:
   - a dedicated link bullet goes with its subtree;
   - in mixed prose, only the token goes;
   - struck links, closed Pomodoros, top-level entry lines, fenced
     examples, text outside `## Pomodoros`, and other days stay.

   Never create the note: an absent note means 0 links, and an
   unreadable note is an error.

4. **Recovery and project settle.** Ordinary Blocked dependents recover
   through the existing engines, stamping `[unblocked:: today]`
   (`unblocked-tasks-resurface-as-ticklers`). When S is a `^prj`, its
   residents are left for the project lifecycle cascade, which runs under
   the maintenance lock after the cancel write. The cascade cancels open
   residents and direct open child projects; open dependents outside that
   project still recover normally. There are **no successor offers** and
   no dependency transfer, unless the label moves dependents
   ([§23](#23-moving-dependents)). Moved dependents never see this
   recovery: they wait on T before S closes.
5. **Feedback.** One composed result names the cancel, the prune count,
   and how many tasks were unblocked. `bob capture` and `bob task relate`
   add settled lifecycle receipts as top-level `project_cascades`; a
   settle failure leaves the cancel in place and tells the user to run
   `bob projects sync`.

For the `cash.md` case, a cancel at 10:20 is byte-identical to the
hand-made cancel at that minute:

```markdown
- [-] #task Sell stocks! [fresh:: 2026-10-16] [closed_at:: 2026-10-22T10:20] [created::2026-10-12] [priority::high] [scheduled:: 2026-10-22] [cancelled:: 2026-10-22] ^sell-stocks
  - 🪢 **LINKS:** duplicate of [[dev_plex_hack_patch#^sell-stocks-now]]
```

### CL5 Verdicts and edge cases

The Rust engine and the JavaScript client use one verdict function each:
Rust in `task_cancel`, JS `planRelationCancelEffects`. The shared `rule`
vectors pin both, so the cue can never disagree with the write.

| Source state | Verdict | Effect |
| --- | --- | --- |
| Open: `[ ]` Ready, `[*]` Next, `[/]` In Progress, `[?]` Blocked (the Task Card Cancel open set) | `cancels` | link and cancel |
| `^prj` task, open | `cancels` (project) | cancel; lifecycle settle takes open residents and direct open child projects with it |
| Done, Cancelled, or any status outside the open set | `already_closed` | link or relabel only; keep the original date; never Done → Cancelled |
| Recurring (`is_recurring_task_line`) | `recurring` | refused before writing; cancel-label rows disabled |
| `~` source is the task this capture item creates | `new_task` | refused before writing, with a `~~` hint |
| Item also completes, starts, Pomodoro-links, or adds `&` / `*` to S | `conflict` | refused `relation_cancel_conflicts_with_item_action` |

More edge cases:

- **Same edge, same label key (`Unchanged`):** no cancel and no log.
  Retries are safe.
- **Relabel from one cancel label to another** on an already-cancelled
  S: relabel only.
- **Relabel away, or unlink:** S stays Cancelled. The nav notice says
  `stays Cancelled · reopen with Alt+]`.
- **T is Cancelled or archived:** allowed. Amber caveat `“T” is
  Cancelled too`. T is never changed.
- **Inverse label typed** (`supersedes`, `duplicated by`): no cancel,
  plus a muted flip hint (CL6).
- **`bob relations rename` into or out of a cancel label:** never
  cancels. The preview warns that the config needs updating.
- **Midnight rollover or a config change between cue and commit:**
  re-plan at commit. If the consequence changed, nav writes nothing
  and re-renders for a fresh Return. Capture always plans at commit,
  so its result reports what happened.

### CL6 The indication

*Status: implemented in capture, cancel-surfaces, nav, and Mac.*

Name the task, change the verb, use ⊘, stay calm.

- **⊘ plus words**, in the existing Cancelled-status tint, marks the
  intended consequence. Meaning never depends on color alone.
- **Amber** stays reserved for caveats (T already cancelled, the `||`
  hide warning).
- **Red** stays reserved for errors and refusals.
- **No strikethrough** on a task that has not been cancelled yet. Bob
  already uses strikethrough for closed ledger children.

Canonical strings. `{S}` and `{T}` are task texts. `{note}` is the
note stem, shown only when S is not in the active note (nav), or for
`~~` (capture). Plurals follow the count.

| Where | Text |
| --- | --- |
| Row meta (nav) / capsule (Mac) / `relations list` / zsh | `⊘ cancels` / `circle.slash cancels` / `⊘ cancels source` / `N links · cancels source` |
| Live sentence (nav, Mac) | `⊘ {S} — {label} → {T}`, source dimmed; remote: `⊘ {S} ({note}) — …` |
| Verdict `cancels` (bob `relation_cancel.message`) | `⊘ Cancels “{S}” · {Status} → Cancelled` |
| Consequence strip (nav) | `⊘ Cancels “{S}” · removes its links from today's open Pomodoros · unblocks dependents` (no Pomodoro clause when S has no block id, as Task Card does) |
| `^prj` suffix | `· takes its 1 open task with it` / `· takes its {N} open tasks with it`, or `· takes its {N} open tasks and {M} sub-projects with it` (`1 sub-project` when M is 1); N counts open residents, [parked ones](idea-notes.md) included, and M counts open direct child projects in the `## Projects` catalog; no suffix when both are 0 |
| Verdict `already_closed` (muted) | `Already Cancelled · link only` / `Stays Done · link only`; capture prints this as a muted human line only |
| Verdict `recurring` (disabled row) | `“{S}” repeats — skip or stop it from the Task Card (Space x)` |
| Verdict `new_task` (disabled row, refusal) | `“{S}” is new — it would be born cancelled · to retire “{T}”, use ~~` |
| Inverse hint (muted) | `“supersedes” never cancels · to retire “{T}”, use ~~ with “superseded by”` (nav says `⇧L` instead of `~~`) |
| Return hint (nav) | `↵ link & cancel` |
| Batch banner (nav) | `⊘ Cancels {N} tasks — ↵ again to confirm` |
| Notice (nav) | `🪢 {S} — {label} → {T} · ⊘ cancelled · removed {n} Pomodoro link · unblocked {k}` |
| Capture row / preview (bob-authored) | `⊘ cancelled “{S}” · {Status} → Cancelled · removed {n} Pomodoro link · unblocked “{D}”`; two or more recovered dependents use `unblocked {k} tasks`; dry run uses `would cancel`, `would remove`, `would unblock` |
| Structured warning `relation_cancelled_source` | `⊘ cancelled “{S}” ({label} “{T}”)`; dry run `⊘ would cancel …` |
| Hand-edit hint (nav, once per burst) | `⊘ “{label}” cancels only from the Links stage or capture · this task stays open` |
| Rename warning | `“{label}” is a cancel label in config.yml — update relations.cancel_labels` |

### CL7 Contracts

*Status: the `capture`, `capture-parse`, `capture-complete`, and
`relations list` fields are implemented.*

All additions are additive, every `schema_version` stays 1, and every
new field is omitted when it does not apply, so older output stays
byte-identical. Names below are final.

- **`capture-complete`, `relation_label` context:**
  - Rows gain `cancels_source: true` when the row's key is
    configured, and `configured: true` on overlay rows.
  - A cancel-label row gets the existing `disabled_reason` when the
    verdict is `recurring` or `new_task`.
  - The response gains
    `relation_cancel: {source: {path, block_id?, text, status_symbol, status_name, project_open_tasks?, project_open_subprojects?}, verdict: "cancels"|"already_closed"|"recurring"|"new_task", message, hint?}`.
    It is present only when at least one cancel label is configured.
    It resolves only the token's source: the item owner for `~`, the
    `~~` token's task for `~~`. It never scans the vault.
- **`capture-parse`:** relation-label spans gain `cancels_source: true`.
- **`capture` (dry run and commit), per item:**
  - `relation_cancels[]: {source: {path, line, block_id, text}, target: {path, block_id, text}, labels[], action: "added"|"relabeled", previous_status, previous_status_name, project_open_tasks?, project_open_subprojects?, cancel_log: "none"|"prepended", pomodoro_links_removed, recovered[]: {path, line, block_id, text}, message}`. One row per source the item cancels; already-closed sources appear only as `relation_updates[].cancel_effect`.
  - A live project cancel may add top-level `project_cascades[]` with the lifecycle settle events. Settle failures add a warning that names `bob projects sync`; the cancel remains committed.
  - `relation_updates[]` rows gain `cancel_effect: "cancelled"|"already_closed"`.
  - `warnings[]` gains `{code: "relation_cancelled_source", label, message}`.
    The human renderer prints the ⊘ row once and does not repeat the
    warning.
  - Refusal codes: `relation_cancels_new_task`,
    `relation_cancels_recurring_task`,
    `relation_cancel_conflicts_with_item_action`.
- **`bob relations list`:** JSON rows gain `cancels_source` and
  `configured`. The human header gains `· N cancel`. Moving-label
  fields (`moves_dependents`, `moving_labels`) are [MD7](#md7-contracts).

### CL8 Architecture

*Status: implemented in the Rust engine, capture, nav, and Mac.*

Three layers, with one authority per surface:

1. **Policy:** label key → cancels or not, plus config validity.
2. **Pure effect plan:** edge delta plus snapshots → source
   transition, optional log line, daily prune, recovery, refusals,
   and summary.
3. **Existing writers:** apply the planned contents through today's
   guarded paths.

- bob owns capture (CLI and Mac). Swift renders bob's flags and
  strings and decides nothing (`mac-capture-is-a-thin-client`).
- nav keeps its JS planner and editor transaction: unsaved buffers,
  same-note transactions, and undo stay local. Obsidian never goes
  through `bob capture`.
- Never call the relation writer and then the cancel UI handler.
  Compose the plans before the write.
- **Shared vectors** `tests/fixtures/task_cancel/vectors.json`
  (bob-cli is the source of truth; bob-plugins copies it
  byte-for-byte) keep the two engines writing identical bytes:
  - `cancel` and `prune` bytes are **generated from nav's current
    Task Card Cancel planners**, so "just like other cancels" is
    checked, not assumed;
  - `rule`, `key`, and `config` are hand-authored from this section.
- **Atomicity, stated honestly:**
  - Capture: S's LINKS, status, and log, T's mirror, today's prune,
    and recovery share one staged, preimage-checked batch.
  - Obsidian, when S's note is the daily note: one transaction and
    one undo.
  - Obsidian, otherwise: S's note commits as one undo step. The
    prune, mirror, and recovery are follow-ups that show a chip on
    failure, and reconcile heals them. This is the contract Task
    Card Cancel already ships with.

### CL vector index

`tests/fixtures/task_cancel/vectors.json` is the single source.
bob-plugins copies it byte-for-byte. A behavior change edits bob-cli
first.

| Section | Pins | Representative cases |
| --- | --- | --- |
| `cancel` | Task Card Cancel source-note bytes (`planTaskCancelBatch`, `reason: ""`, `date`, `stamp`) | each open status; fields present or absent; existing `❌ CANCEL LOG` prepend vs none; already Done or Cancelled; recurring refused; `^prj`; `cash-md-cl4` |
| `prune` | immediate Pomodoro prune (`planDeferredPomodoroLinkCleanup`) | dedicated bullet with children; mixed-prose token; struck link kept; closed Pomodoro kept; top-level entry kept; fenced example kept; outside `## Pomodoros` kept; several links; empty daily note |
| `rule` | verdict and `cancels` for an edge | every CL5 row; every CL1 never path; the CL3 table |
| `key` | cancel-label matching (`relation_label_key`) | case/spacing/colon; inverses; substrings |
| `config` | YAML → effective keys and warning count | missing, `null`, `[]`, scalar, mapping, non-string, illegal label, duplicate keys, invalid `linked_from_lines` beside valid `cancel_labels` |

## 18. Complete labels

A **complete label** is a relation label listed in
`relations.complete_labels`. Committing one through an explicit
relation gesture marks the relation's **source** Done exactly as that
surface's managed Done gesture would.

### CP1 The rule

*Status: implemented in capture and nav.*

When an explicit relation gesture **adds** a complete label to an open
task, or **relabels** one of its links **into** a complete label, the
same gesture marks that task (the relation's **source**) Done exactly
as that surface's managed Done gesture would. Nothing else completes
because of a label, and nothing ever reopens because of one.

**Explicit gestures** are capture `~` / `~~` (CLI and Mac), the nav
Links-to and Linked-from stages (`l` / `⇧L` → `⌃↵`), counted or
marked batches in those stages, and `bob task relate` ([§23 MD9](#md9-bob-task-relate)).

It **never** fires on: reconcile, `bob relations rename` (including
`--reverse`), hand edits of LINKS, agent edits, unlink, relabel *away*
from a complete label, mirrors, vault sync, config changes, or an
`Unchanged` re-add.

It **fires once, at commit.** It is never a state that reconcile
enforces. A reopened source stays open. Only a *new* explicit add or
relabel can complete it again.

**The source closes, always.** Closing labels are phrased from the
task that closes: "S duplicate of T" cancels S; "S implemented by T",
"S verified by T", and "S extended by T" complete S.

### CP2 Config

*Status: implemented; chezmoi enables `implemented by`, `verified by`, and
`extended by`, each with `dependents: move` ([MD2](#md2-config)).*

The config lives in chezmoi `home/dot_config/bob/config.yml`. bob's
built-in default is `[]`.

```yaml
# Task relations (docs/task-relations.md in bob-cli).
relations:
  # linked_from_lines: true   # write 🪢 LINKED FROM mirrors (default)
  cancel_labels:
    - label: duplicate of
      dependents: move
    - label: superseded by
      dependents: move
    - label: obsoleted by
      dependents: free
    # - merged into
  # Committing a link with one of these labels also completes (marks Done) the task
  # the label is phrased from ("S implemented by T" completes S), exactly as
  # Ctrl+Enter or capture `!` would. Matched like cancel_labels. Empty completes
  # nothing. A bare string frees dependents; only the `dependents: move`
  # mappings below move them ([§23](#23-moving-dependents)).
  complete_labels:
    - label: implemented by
      dependents: move
    - label: verified by
      dependents: move
    - label: extended by
      dependents: move
```

- **Matching** uses `relation_label_key`. `Implemented  By:` matches;
  `implements`, `verifies`, and `implement` do not. There is no
  substring or fuzzy matching.
- **Entries.** The same string-or-mapping grammar as [CL2](#cl2-config),
  including optional `dependents: free | move` on complete-label
  mappings. See [§23 MD2](#md2-config).
- **Parsing fails toward fewer completes**, and is CL2's verbatim:
  - A missing key, `null`, or `[]` is a valid empty policy.
  - A non-sequence value warns
    `invalid relations.complete_labels in <path>: expected a list of relation labels; completing nothing`
    and yields an empty set.
  - An entry that is not a string, or not a legal relation label
    (the writer's length and character rules in §3.2), warns and is
    skipped.
  - Entries that share a key collapse.
  - A `complete_labels` problem never becomes a `ConfigError`, and
    never changes `linked_from_lines`.
- **One effect per label.** A key listed in both lists closes nothing.
  bob drops it from **both** lists and warns once:
  `relations: “{label}” is in both cancel_labels and complete_labels in <path>; it closes nothing`.
  This rule also governs cancel parsing, in Rust and JS. It is the
  only change to shipped cancel behavior, and it is reachable only
  through a misconfiguration. See [CL2](#cl2-config).
- **Hide is not disable.** A hidden or `||` one-off complete label
  still completes when typed
  (`relation-label-hide-is-suggestions-only`). To turn the effect
  off, change the config.
- **Catalog overlay.** A configured complete label appears in
  suggestions and in `bob relations list -a` even with zero uses. It
  is marked `configured`, ranks as a zero-use row, and is never
  boosted. Hidden still wins.
- **Host-wide YAML**, like `linked_from_lines`. It never goes in the
  per-host label journal, and bob never edits `config.yml`.

### CP3 Which task completes

*Status: implemented in capture and nav.*

The source is always the task the label is phrased from: "S
implemented by T" completes S, and "S extended by T" completes S.

| Gesture | Source S (completed) | Target T (unchanged) |
| --- | --- | --- |
| Task Card `l` → `⌃↵` | task under the cursor | picked task |
| Task Card `⇧L` → `⌃↵` | **picked task**, possibly in another note | task under the cursor |
| Capture `@note+id ~t:id\|"implemented by"` | routed existing task | picked task |
| Capture `New task ~~ref:id\|"implemented by"` | **picked existing task** | the new task |
| Capture `E3 @work ~~work:e2\|"extended by"` | **picked existing task E2** | the new task E3 |
| Capture `New task ~old:id\|"verified by"` | — refused `relation_completes_new_task` | — |
| Counted `N Ctrl+Shift+L` / marked rows | each source | one target (second Return if ≥2 closes) |

`~~` routes the existing task as the link source, so in
`E3 @work ~~work:e2|"extended by"` the existing E2 is S and the newly
minted E3 is T. Only an explicit add or relabel of S's link into a
configured complete label completes S; the bare-string examples elsewhere
free dependents, while the managed `dependents: move` mappings move them.

### CP4 What one commit writes

*Status: implemented in capture and nav.*

**Capture (CLI and Mac)** stages the LINKS edit, T's mirror, and the
[`!note:id` close](capture.md#completing-tasks-with) together.

1. Bob completes S, including a Blocked source, and closes eligible
   embedded subtasks. A recurring S also gets a next occurrence.
2. Bob recovers eligible dependents. [Moved dependents](#23-moving-dependents)
   already wait on T, so they get no `[unblocked::]` stamp or offer.
3. Successors join the batch's numbered offers. `-p` selects them and
   `--require-pull-in-choice` can require a decision.
4. Bob retires the completed tasks' links in today's daily note after
   placing selected successors.

**Obsidian (nav)** runs exactly what Ctrl+Enter on the task line runs:

1. S's note, one write: the LINKS add or relabel plus the cycler's own
   Done line rewrite. One Ctrl+Z restores both.
2. T's LINKED FROM mirror, as the usual best-effort follow-up.
3. After the stage closes, the cycler's
   `finalizeClosedTasks([S], context)`: recovery, embed retirement, the
   Unblocked notice, and the successor picker.

Ctrl+Enter on a task line strikes no plain Pomodoro Task Link
immediately, so this path strikes none either; reconcile retires it as
it does after Ctrl+Enter today.

When the complete label would move at least one dependent other than
T, nav delegates the whole gesture to `bob task relate`
([§23 MD8](#md8-architecture-and-atomicity)). Delegated completes use
`!` semantics: they strike scoped Task Links at once. Zero-move
completes keep this Ctrl+Enter path.

**No Work Log, no Cancel Log, no freshness stamp.** Done never writes
them, so neither does this.

### CP5 Verdicts and edge cases

*Status: implemented in capture and nav.*

In capture, the label picker shows the effect on the source. A
`completes` verdict leaves the row selectable. The dry run or submission
then checks the recurrence rule and dates.

| Source state | Picker verdict | Effect |
| --- | --- | --- |
| Completable: `[ ]` Ready, `[*]` Next, `[/]` In Progress, `[?]` Blocked | `completes` | link and complete (Blocked included, as `!` allows) |
| `^prj` task, completable | `completes` (project) | as `!` / Ctrl+Enter; copy adds "its N open tasks stay open" |
| Done, Cancelled, or any other status | `already_closed` | link or relabel only; never Cancelled → Done; keep original date |
| Existing recurring source in a completable status | `completes` | [Close this occurrence](recurring-tasks.md#done-planning) and create the next one. In Obsidian, this needs Bob Ledger Tools. |
| `~` source is the task this capture item creates | `new_task` | refused before writing, with a `~~` hint |

Capture also checks the whole draft before writing.

- With `~`, an `&` or `*` in the same item conflicts with completing S.
  With `~~`, a `*` naming S conflicts. Both cases return
  `relation_complete_conflicts_with_item_action`.
- Labels that would both complete S and cancel or merge it return
  `relation_close_effects_conflict`, even across separate items.

More edge cases:

- **Same edge, same label key (`Unchanged`):** no-op. Retries are
  safe.
- **Relabel from one complete label to another** on an already-Done
  S: relabel only.
- **Relabel away, or unlink:** S stays Done. The nav notice says
  `stays Done · reopen with Alt+[`.
- **T is Cancelled or archived:** allowed, with the amber caveat
  `“{T}” is Cancelled`. T is never changed.
- **T is open:** normal, and no caveat. `verified by` usually points
  at an open verification task.
- **Inverse label typed** (`implements`, `verifies`): no completion,
  plus a muted flip hint (CP6).
- **`bob relations rename` into or out of a complete label,**
  including `--reverse`: never completes. The preview warns that the
  config needs checking.
- **Midnight rollover or a config change between cue and commit:**
  re-plan at commit. If the consequence changed, nav writes nothing
  and re-renders for a fresh Return. Capture always plans at commit,
  so its result reports what happened.
- **Old cycler** (nav finds `api.version < 3`): complete-label rows
  are disabled with
  `Update Task Status Cycler to complete from a link`, and nothing
  completes.

### CP6 The indication

*Status: implemented in capture, nav, and Mac.*

Name the task, change the verb, use ✓, stay calm.

- **✓ plus words**, in the Done-status green, mark the consequence;
  meaning never depends on color.
- **Red** stays for errors; **amber** stays for caveats.
- **No strikethrough** before the write.
- **Mac:** `checkmark.circle` + green, matching the picker's Done
  glyph and `!`'s seal.

Canonical strings. `{S}` and `{T}` are task texts. `{note}` is the
note stem, shown only when S is not in the active note (nav), or for
`~~` (capture). Plurals follow the count.

| Where | Text |
| --- | --- |
| Row meta (nav) / capsule (Mac) / `relations list` / zsh | `✓ completes` / `checkmark.circle completes` / `✓ completes source` / `N links · completes source` |
| Live sentence (nav, Mac) | `✓ {S} — {label} → {T}`, source dimmed; remote: `✓ {S} ({note}) — …` |
| Verdict `completes` (bob `relation_complete.message`) | `✓ Completes “{S}” · {Status} → Done` |
| Consequence strip (nav) | `✓ Completes “{S}” · unblocks dependents · offers successors` |
| `^prj` suffix | `· its {N} open tasks stay open` |
| Verdict `already_closed` (muted) | `Already Done · link only` / `Stays Cancelled · link only` / `Stays {Status} · link only` |
| Verdict `completes` on a recurring source | `✓ Completes “{S}” · {Status} → Done · Bob writes the next occurrence` (closes through the recurrence planner) |
| Verdict `new_task` (disabled row, refusal) | `“{S}” is new — it would be born done · to finish “{T}”, use ~~` |
| Inverse hint (muted) | `“{typed}” never completes · to finish “{T}”, use ~~ with “{label}”` (`~` from `~~`; nav says `⇧L` / `l`) |
| Return hint (nav) | `↵ link & complete` |
| Batch banner (nav) | `✓ Completes {N} tasks — ↵ again to confirm`; mixed: `Closes {N} tasks · ✓ {a} · ⊘ {b} — ↵ again to confirm` |
| Notice (nav) | `🪢 {S} — {label} → {T} · ✓ done · unblocked {k}`, plus the cycler's returned successor text |
| Capture row / preview (bob-authored) | `✓ completed “{S}” · {Status} → Done · struck {n} Pomodoro link · unblocked “{D}”`, then `!`'s ledger and offer rows; dry run says `would complete` / `would strike` / `would unblock` |
| Structured warning `relation_completed_source` | `✓ completed “{S}” ({label} “{T}”)`; dry run `✓ would complete …` |
| Both-effects refusal | `“{S}” can't be both cancelled and completed in one commit` |
| Hand-edit hint (nav, once per burst) | `✓ “{label}” completes only from the Links stage or capture · this task stays open` |
| Rename warning | `“{label}” is a complete label in config.yml · a rename never completes anything — check relations.complete_labels` |
| Mac submit hint | `Capture & complete {N} task(s)`; mixed with cancels: `Capture & close {N} tasks` |

### CP7 Contracts

*Status: implemented.*

All additions are additive, every `schema_version` stays 1, and every
new field is omitted when it does not apply, so output with no
`complete_labels` stays byte-identical. Names below are final.

- **`capture-complete`, `relation_label` context:**
  - Rows gain `completes_source: true` when the row's key is
    configured, and the shared `configured: true` on overlay rows.
  - A `new_task` verdict disables the complete-label row with
    `disabled_reason`. Recurring sources stay selectable.
  - The response gains
    `relation_complete: {source: {path, block_id?, text, status_symbol, status_name, project_open_tasks?}, verdict: "completes"|"already_closed"|"new_task", message, dependents_estimate?, hint?}`.
    It is present only when at least one complete label is configured.
    It never scans the vault. It sits beside `relation_cancel` when
    both kinds are configured.
- **`capture-parse`:** relation-label spans gain `completes_source: true`.
- **`capture` (dry run and commit), per item:**
  - `relation_completes[]: {source: {path, line, block_id, text}, target: {path, block_id, text}, labels[], action: "added"|"relabeled", previous_status, previous_status_name, project_open_tasks?, task_complete, message, dependents?}`.
    `task_complete` is exactly the object `!note:id` reports for S,
    with `raw` set to the relation token. It is serialized only for
    sources that completed.
  - `relation_updates[]` rows gain
    `complete_effect: "completed"|"already_closed"`.
  - `warnings[]` gains `{code: "relation_completed_source", label, message}`.
    The human renderer prints the ✓ row once.
  - Offers join top-level `pull_in` and its numbering.
  - Refusal codes include `relation_completes_new_task`,
    `recurring_rule_unsupported`, `recurring_undated`,
    `relation_complete_conflicts_with_item_action`,
    `relation_close_effects_conflict`.
- **`bob relations list`:**
  - JSON rows gain `completes_source`, and the top level gains
    `complete_labels?` (a count);
  - the human header gains `· N complete`;
  - rows read `✓ completes source`.
  Moving-label fields (`moves_dependents`, `moving_labels`,
  `dependents_estimate`, `dependents`) are [MD7](#md7-contracts).

### CP8 Architecture

*Status: implemented in Rust capture and nav.*

- **One Done per engine, never a new one.**
  - Rust: complete-label commits call the same function `!` calls.
    `complete-capture` extracts it from `plan_task_complete_item`, so
    `!` output stays byte-identical.
  - JS: the cycler owns Done. Nav calls the cycler `api` v3:
    - `completeTaskLineText(lineText, {date})` returns
      `{ok: true, unchanged, lineText}` with the exact fallback bytes;
      already-closed lines have `unchanged: true`, while recurring and
      non-task lines return `{ok: false, reason}`. Ctrl+Enter shares the
      same rewrite;
    - `finalizeClosedTasks(identities, context)` runs the post-Done
      pass.

    Plugins never import each other's `main.js`.

- **Policy layer shared with cancel:**
  - Rust: `RelationsConfig::close_effect(key) -> Option<CloseEffect>`,
    where `enum CloseEffect { Cancel, Complete }`, and one parser for
    both lists.
  - JS: one loader, `loadRelationsCloseLabels()` →
    `{cancel, complete, warnings}`, of which
    `loadRelationsCancelLabels()` becomes a view.
- **Shared vectors** are
  `tests/fixtures/relation_complete/vectors.json`. bob-cli is the
  source, and bob-plugins copies it byte-for-byte.
  - `done` is generated from the cycler's
    `rewriteTaskLineForLocalFallback`, which writes `[completion::]`
    through the shared close-field twin (`taskCloseSet`), and a Rust
    test proves `complete_task_tree`'s root rewrite writes the same
    bytes. The vectors are date-only: generated with no close minute or
    placer, the twin writes the date alone. A live complete passes the
    gesture stamp's minute to `completeTaskLineText`, which adds
    `[closed_at::]` beside that date (see
    [Task birth and close minutes](task-instants.md#witness-rule)).
  - `rule`, `key`, and `config` are hand-authored from this section.
- **Atomicity, stated honestly:**
  - Capture is one staged, preimage-checked batch.
  - Nav writes S's note in one transaction with one undo. The mirror
    and the post-Done pass are follow-ups, the same contract
    Ctrl+Enter and cancel labels ship with.
- **Mac decides nothing** (`mac-capture-is-a-thin-client`).

### CP vector index

`tests/fixtures/relation_complete/vectors.json` is the single source.
bob-plugins copies it byte-for-byte. A behavior change edits bob-cli
first.

| Section | Pins | Representative cases |
| --- | --- | --- |
| `done` | cycler local-fallback Done bytes (`rewriteTaskLineForLocalFallback` + `taskCloseSet`) | each completable status; fields present or absent; `#prj_is_blocked`; `^prj`; existing `[completion::]`; CRLF; already Done or Cancelled unchanged; recurring refused |
| `rule` | verdict, `effect`, and refusal for an edge | every CP5 row; every CP1 never path; the CP3 table; both-effects; both-lists |
| `key` | complete-label matching (`relation_label_key`) | case/spacing/colon; inverses `implements` / `verifies`; substring `implement` |
| `config` | YAML → effective cancel and complete keys and warning count | missing, `null`, `[]`, scalar, mapping, non-string, illegal label, duplicate keys, a key in both lists (dropped from both), `cancel_labels` alone |

## 19. Text mentions

A **task mention** is an inert, derived back-reference. Task S's own
text contains a block link to task T. The target's generated LINKED
FROM line gains `[[S]] (💬 mentions)`, which reads "S mentions this".
Nothing is written on S except a silent `^id`. A dependency or
relation on the pair wins. Mentions never enter the label catalog.

The user-facing walkthrough is
[See which tasks mention a task](guides/see-task-mentions.md).

### 19.1 Vocabulary

- **Task mention**: the stored `(💬 mentions)` LINKED FROM entry for
  a pair `(S, T)`. It is **not a relation**. It has no label and no
  gestures, and it is never a closing label.
- **Occurrence**: one counted link inside S's text. A pair has one or
  more occurrences.
- **Display kind** (plugins only): `embed` when every occurrence of
  the pair is an embed; otherwise `mention`.
- **Site** (plugins only): where an occurrence sits. One of `title`,
  `note` (a child bullet), `cancel_log`, `schedule_log`, `work_log`,
  or `rotten_log`.

### 19.2 What counts (M1–M8)

A block link in S's text becomes an occurrence only if every rule
holds. Rust and JS both implement these rules and are pinned by the
same vectors.

- **M1 Owner.** Walk up from the link's line to the nearest list-item
  ancestor that is a `#task` line under the vault's Tasks settings;
  the task's own line counts. A nested `#task` owns its own subtree.
  A link with no `#task` ancestor is not a mention. That excludes
  note prose, headings, and Pomodoro ledger rows, because Pomodoros
  are not `#task` lines.
- **M2 Edge lines.** A link on, or anywhere under, a Depends-On,
  BLOCKS, MOVED, legacy Sub-projects, LINKS, or LINKED FROM child is not a mention.
  This applies to every parse verdict except not-a-line, so malformed
  rows are excluded too. This rule also prevents feedback loops.
  Cancel, Schedule, Work, and Rotten Log headers and their entries
  **do** count.
- **M3 Spans.** Skip fenced code, inline code, `%%…%%` comments
  (inline and multi-line), inline Dataview field values
  (`[key:: …]` / `(key:: …)`), and blockquoted lines. Build on the
  shared `block_link_spans` scanner and its JS twin.
- **M4 Target.** The link must resolve, with the relation resolver
  (same note, basename, path, or the explicit `done/` form), to a
  `#task` line carrying that `^id`, unique in its note. Unresolved
  links, duplicate ids, non-task blocks (`^h-…`), heading links, note
  links, and self-links are ignored **silently**. There is no new
  warning kind.
- **M5 Forms.** Plain, aliased, embedded `![[…]]`, and struck
  `~~[[…]]~~` links all count. An occurrence is display `embed` when
  it is an embed, or when it is an exact-struck sole link (a bullet
  whose whole content is `~~[[…]]~~`; this is the cycler's retired
  embed). Otherwise it is display `mention`.
- **M6 Proxy rows.** A task whose description is exactly one embed is
  never a source. The description is what remains after the checkbox,
  tags, inline fields, and `^id`; for example `- [x] #task ![[n#^t]]`.
- **M7 Precedence.**
  - If S's Depends-On names T, or T's Depends-On names S, whatever
    the status, the pair gets **no mention entry**. T's Depends-On or
    BLOCKS line already names S.
  - If S's LINKS line has an accepted entry for T, the pair's entry
    is the **relation** entry with its label, as today.
  - Otherwise the pair gets the **mention** entry.
  - Dependencies suppress unlabelled relation entries; labelled relations stay.
- **M8 Scope.** Sources come from the same note set reconcile already
  scans for LINKS sources: active notes (writable, so they can be
  minted), the previous daily note (read-only), and every
  `done/**/*.md` (read-only). Targets must be writable for a stored
  entry, exactly as for relations.

### 19.3 Projection

```text
pairs(T)  = { S : S's own text holds ≥ 1 occurrence of T under M1–M6, S ≠ T }
mirror(T) = sort_canonical( relation entries for T, as today
                          ∪ { ([[S]], "💬 mentions") : S ∈ pairs(T)
                                ∧ no dependency joins (S, T)
                                ∧ S has no relation entry for T } )
```

The sort order is the existing canonical BK21 order. Storage is never
grouped; only the chips group.

### 19.4 Storage and the reserved label

```markdown
- [-] #task Add support for hidden, superseded memory strands! [cancelled:: 2026-08-30]
  ^old-supersede
  - OBSOLETE: See [[#^supersede]]!
- [x] #task Launch tale to make superseding better! [completion:: 2026-09-02] ^supersede
  - 🪢 **LINKED FROM:** [[#^old-supersede]] (💬 mentions)
```

- **Grammar unchanged.** A mention is `<link> (💬 mentions)` in the
  existing `<link>[' (' <label> ')']` mirror slot.
- **Reserved `💬`.** `💬` (U+1F4AC) as a label's first code point is
  reserved:
  - On LINKED FROM, exactly `💬 mentions` (after the usual collapse)
    marks a mention entry. Any other `💬…` label makes the line
    malformed.
  - On LINKS, any `💬…` label makes the line malformed. It is warned
    about and left untouched, per [§3.6](#36-malformed).
  - Every authored writer refuses a `💬…` label with
    `💬 is reserved for text mentions`. That covers capture `|` /
    `||`, the nav Links and Linked-from stage label fields,
    `bob relations rename` / `hide` / `unhide` / `reverse`, and
    `relations.cancel_labels` / `complete_labels` (an invalid entry
    is warned about and dropped).
- **Typed in memory.** Parsers return a typed kind (relation or
  mention). A mention's spelling never surfaces as a label: not in
  the catalog, suggestions, inverse phrases, rename spans, or the
  cancel/complete policy.
- **No stored excerpts.** Quotes are live only.

### 19.5 Identity, minting, lifecycle, and uncertainty

- **Identity is (S, T)**, by vault path plus block id. Several
  occurrences collapse to one entry. A → B and B → A are independent.
- **Minting.** An active, writable, id-less source gets a silent
  `mint_block_id(description, used)` mint. It happens in the
  reconcile pass, capture batch, or nav courtesy write that first
  needs it, and only when the entry would actually be stored: T is
  writable, no dependency joins the pair, and there is no relation.
  The existing quiet-deferral rule (LR5) applies. Sources in `done/`
  or the previous daily note are never minted; if they have no id,
  they are not listed. Dry runs and rendering mint nothing. When
  either switch is off, nothing is minted for mentions.
- **Lifecycle.** Closing, cancelling, reopening, or archiving either
  end changes nothing. The cycler's embed ↔ strike retirement is the
  same pair, so zero bytes change. Deleting the link removes the
  entry on the next write path. Moves and renames rely on generic
  link rebasing.
- **Never prune on uncertainty.** A source is uncertain when any of
  these holds:
  - its note has a duplicate `^id` for S;
  - S's LINKS or Depends-On line is malformed;
  - T's Depends-On line is malformed (for that pair);
  - S's note has an unclosed code fence.

  Existing entries naming an uncertain source are kept byte-for-byte
  with their label, and the source is never newly added.

- **Inertness.** Every guarantee in [§2](#2-what-relations-never-do)
  and LR18 carries over word for word. A mention never changes a
  status, lane, `[fresh::]`, `[keeps::]`, `[unblocked::]`, schedule,
  priority, `[id::]`, `[dependsOn::]`, the `]s` walk, the plan
  budget, successor offers, or any Task Link logic. The only edit on
  S is a minted `^id`.

### 19.6 Kill switch and outputs

```yaml
relations:
  linked_from_lines: true # unchanged: false removes every LINKED FROM line
  linked_from_mentions: true # mentions; default true
```

- `false` removes only `(💬 mentions)` entries on writable tasks,
  deleting a line left empty. It mints nothing for mentions. Plugins
  show no mention chips, and nav and capture write none. The switch
  is lossless: flipping it back rebuilds byte-identical lines
  (MN13).
- An invalid value falls back to the default and warns, in the
  `linked_from_lines` wording pattern. Rust, nav, and ledger-tools
  read the key from `~/.config/bob/config.yml` (`BOB_CONFIG_FILE` /
  `XDG_CONFIG_HOME`).
- **`bob task reconcile` JSON** (additive; `schema_version`
  unchanged):
  - `linked_from_line_updates[]` rows gain `mentions_added` and
    `mentions_removed`, the mention subsets of `added` and
    `removed`.
  - `minted_relation_source_block_ids[]` rows gain
    `reason: "relation" | "mention"`. A source minted for both
    reports `relation`.
  - A new top-level `mention_edges` counts listed mention entries.
  - No new warning kinds. Human output shows mention counts in the
    existing `🪢` group, in its style, for example `+2 💬`.
- **Capture JSON** (additive; every `schema_version` stays 1):
  - Per item, mention mirrors appear in the existing
    `linked_from_line_updates[]`, with the same `mentions_added` /
    `mentions_removed` fields.
  - Mints appear in `minted_relation_block_ids[]` with
    `reason: "mention"`.
  - Skips appear in `mirror_skipped[]` with the existing reasons.
  - A draft with no task block links produces byte-identical output
    to today.

### 19.7 Visual design

The row must answer three questions without a click: _what is
deliberate_, _what was said_, and _why this is here_. It must do that
in Bob's existing chip language, with **no new colour**: [§10](#10-chips)
says colour carries status, never direction. Text, italics, and the
`💬` glyph carry provenance.

Live Preview and Reading view, plugin present:

```text
☑ Launch tale to make superseding better!
  🪢 linked from  followed up by (○ Fix flaky capture retries  ↗ bob)
                  ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
                  💬 mentioned in (⊘ Add support for hidden, superseded mem…)
                  ▏ “OBSOLETE: See ⟦this task⟧!”
                  💬 embedded in  (☑ Read sase_sites_platform!  ↗ sase_sites)
```

- **Grouping.** Relations come first, then a hairline dotted divider
  (`1px dotted var(--background-modifier-border)`), then mentions.
  Each mention gets its own visual row, like labelled relation rows
  today. A row that holds only mentions has no divider.
- **Pill.** `💬 mentioned in` or `💬 embedded in`, in the existing
  muted small-caps `.bob-relation-pill`, plus `.is-mention` for
  italics (the convention for reported speech). The pill is
  focusable (`tabindex=0`, `aria-haspopup="dialog"`, aria label
  `Why is this here? ‹S› mentions this task in its text`).
- **Chip.** The unchanged `bob-dep-chip`: status mini-checkbox, about
  40 characters of title, `↗ note` when cross-note, `#hide` muted,
  and closed tasks dimmed but never struck.
- **Quote line.** Shown only for display `mention` at a non-`title`
  site, when the occurrence's line still has a letter or digit after
  removing the list marker, checkbox, and every block-link token. It
  is one muted line with a 2 px left rule. The link token becomes
  its alias, or else **this task**, highlighted with
  `--text-highlight-bg`. Fit about 80 characters with a middle
  ellipsis that keeps the token visible. With several prose
  occurrences, quote the first in document order. Sole-link and
  title mentions get no quote, because the chip already says it all.
- **Click.** Clicking a mention chip opens S **at the first
  occurrence** (line and column), scrolled into view, with a brief
  highlight of about 1.2 s and no animation under reduced motion.
  Mod-click opens a new pane. Hovering keeps the existing Obsidian
  page preview of S.
- **Controls.** A mention chip has **no ×**. Removal gestures are
  refused with the notice below.
- **Mixed pair.** When S both relates to and mentions T, the relation
  chip keeps its label and ×, plus a small muted trailing `💬` titled
  `Also mentioned in its text`. The × removes only the relation; nav
  then downgrades the entry to a mention and shows the unlink
  notice.
- **Density.** The existing LC9 collapse (three or more closed →
  `✓×N`) applies per group. More than five open mentions show the
  first five plus a `+N more` toggle.
- **Stale.** A stored mention that is no longer live gets the
  existing dashed style, with the tooltip
  `No longer mentioned here · refreshes on the next reconcile`. A
  live mention missing from the text is appended in canonical order,
  as relations are today.
- **Embed echo.** When a LINKED FROM row renders inside a
  transclusion hosted in S's note, hide that row's `embedded in`
  entries whose source note is the host note. Hide the whole row if
  nothing else is left.
- **Without the plugin** the line still reads as English:
  `🪢 LINKED FROM: ^old-supersede (💬 mentions)`.

The context card opens on pill hover (after the usual hover delay),
keyboard focus, or click. It is non-modal, stays open while hovered
(WCAG 1.4.13), and Escape dismisses it and returns focus to the pill:

```text
┌────────────────────────────────────────────────────────────┐
│ 💬 Mentioned in another task's text · not a relation        │
│ ⊘ Add support for hidden, superseded memory strands!       │
│   sase_memory_webs · mentioned 2× in this task              │
│ ▏ “…OBSOLETE: See ⟦this task⟧! The new tale covers it…”     │
│   in a note under it                                        │
│ ▏ “Merged into ⟦this task⟧ after review”                    │
│   in its Cancel Log                                         │
│ ↵ Open at the mention                         Esc to close  │
└────────────────────────────────────────────────────────────┘
```

The card shows up to three occurrences (excerpt about ±60 characters,
token highlighted, location underneath), then `+N more`. Each listed
occurrence is itself clickable and opens S at that occurrence.

Task Card and Linked-from stage:

```text
Linked from…   3 · 1 relation · 2 💬

CURRENT
  followed up by   ○ Fix flaky capture retries                 bob
  💬 mentioned in  ⊘ Add support for hidden, superseded mem…   sase_memory_webs
                   “OBSOLETE: See ⟦this task⟧!”
```

**Copy strings** (exact; every implementation uses these):

| Use                   | Text                                                                                                                                                     |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Stored label          | `💬 mentions`                                                                                                                                            |
| Pills                 | `💬 mentioned in` · `💬 embedded in`                                                                                                                     |
| Row tooltip           | `Tasks linking here · relations and 💬 text mentions · live`                                                                                             |
| Stale tooltip         | `No longer mentioned here · refreshes on the next reconcile`                                                                                             |
| Card header           | `💬 Mentioned in another task's text · not a relation`                                                                                                   |
| Card locations        | `in its title` · `in a note under it` · `in its Cancel Log` · `in its Schedule Log` · `in its Work Log` · `in its Rotten Log` · `embedded as a sub-task` |
| Card count            | `mentioned N× in this task` (only when N ≥ 2)                                                                                                            |
| Card action           | `↵ Open at the mention`                                                                                                                                  |
| Removal refusal       | `💬 This comes from a link in ‹S›'s text · edit it there (↵ opens it)`                                                                                   |
| Mixed marker title    | `Also mentioned in its text`                                                                                                                             |
| Unlink notice (mixed) | `Unlinked ‹S› · it still mentions this task in its text`                                                                                                 |
| Reserved label        | `💬 is reserved for text mentions`                                                                                                                       |
| Generated-line notice | `🪢 LINKED FROM is generated from other tasks' LINKS lines and text · change it with Ctrl+Shift+Alt+L`                                                   |
| Task Card count       | relations only: unchanged `N · ‹first name›`; mentions only: `M 💬 · ‹first name›`; both: `N · R relation(s) · M 💬`                                     |

### 19.8 Update paths

| Path                                          | Trigger                                                               | Latency   | Writes                                                                                                                              |
| --------------------------------------------- | --------------------------------------------------------------------- | --------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| ledger-tools live index                       | any edit, including unsaved editor text                               | instant   | none; chips update on an **existing** row                                                                                           |
| nav courtesy write                            | the cursor leaves an edited line and the note's mention pairs changed | seconds   | T's LINKED FROM (same note: one transaction with any S mint; cross-note: preimage-checked follow-up); silent on success and failure |
| capture                                       | a capture whose written notes change mention pairs                    | at commit | T's mirror and S's mint join the staged batch                                                                                       |
| `bob task reconcile` (Mac cron, every 15 min) | vim, agent, and sync edits; anything a courtesy write missed          | ≤ 15 min  | the authority: projects, mints, repairs, removes                                                                                    |

Reconcile stays the authority. Writes happen only when the _set_ of
pairs changes, never per keystroke.

### 19.9 `relationIndex` v2

`api.relationIndex.version` is 2.

- `incoming()` and `outgoing()` keep returning **relations only**, so
  no v1 consumer can offer a removal it cannot perform.
- `linkedFrom(path, blockId)` returns typed rows:
  - `{kind: "relation", source, label, alsoMentioned, …}`;
  - `{kind: "mention", source, display: "mention"|"embed", count, occurrences: [{line, ch, site, excerpt}]}`
    (dependency-joined pairs omitted).
- Pure `scanMentions(content, path)` returns that note's resolved
  `(S, T)` pairs with their occurrences, for nav's courtesy write.
- `labelSuggestions` never includes the reserved spelling.

### 19.10 MN vectors

Extend as needed; never renumber.

| #    | Situation                                                                                                 | Outcome                                                                                                       |
| ---- | --------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| MN1  | S's title contains `[[#^t]]`; T is a `#task`                                                              | T gains `[[#^s]] (💬 mentions)`; S gains nothing except a possible `^id`                                      |
| MN2  | S's child `Merged into [[n#^t]]`                                                                          | same, cross-note form; JS quote `Merged into ⟦this task⟧`                                                     |
| MN3  | link under a nested `#task` beneath S                                                                     | the nested task is the source                                                                                 |
| MN4  | link on an edge line of S, or on T's own LINKED FROM                                                      | no mention, no feedback loop                                                                                  |
| MN5  | link in a Pomodoro child, heading, note prose, fenced or inline code, `%%…%%`, `[k:: …]`, or a blockquote | no mention                                                                                                    |
| MN6  | target is `^h-…`, a heading, unresolved, a duplicate id, or S itself                                      | no mention, no warning                                                                                        |
| MN7  | `- ![[n#^t]]` under S; T closes (cycler writes `~~[[n#^t]]~~`); T reopens                                 | one entry throughout, display `embed`; zero mirror bytes change                                               |
| MN8  | S has `🪢 LINKS: duplicate of [[T]]` and prose `duplicate of [[T]]`                                       | one `(duplicate of)` entry; JS relation row marked also-mentioned                                             |
| MN9  | S depends on T, or T depends on S, and S mentions T                                                       | no mention entry                                                                                              |
| MN10 | S mentions T twice                                                                                        | one entry; JS count 2                                                                                         |
| MN11 | source active and id-less                                                                                 | minted and listed (`reason: "mention"`)                                                                       |
| MN12 | source in `done/` or the previous daily note, id-less                                                     | not listed; no write there                                                                                    |
| MN13 | `linked_from_mentions: false`, then `true`                                                                | only mention entries removed, then rebuilt byte-identically                                                   |
| MN14 | delete every LINKED FROM line, reconcile twice                                                            | identical bytes; the second run changes nothing                                                               |
| MN15 | a `💬…` label through capture, a stage, rename/hide/reverse, or the close-label config                    | refused with the reserved-label message                                                                       |
| MN16 | a pre-feature parser reads `(💬 mentions)`                                                                | accepted as a labelled entry                                                                                  |
| MN17 | any mention add or remove                                                                                 | every status, lane, field, Pomodoro section, Depends-On, and BLOCKS line byte-identical except a minted `^id` |
| MN18 | a mention typed, then the cursor leaves the line                                                          | T's row exists within seconds; the live chip showed before that if a row already existed                      |
| MN19 | click, and stage remove, on a mention chip                                                                | opens S at the occurrence / refused with the notice                                                           |
| MN20 | T embedded under S, viewed in S's note                                                                    | the embedded T shows no `embedded in` S echo                                                                  |
| MN21 | proxy row `- [x] #task ![[n#^t]]`                                                                         | no mention                                                                                                    |
| MN22 | Rust and JS on every fixture vector, with Unicode before the link                                         | identical occurrence sets                                                                                     |
| MN23 | S has an uncertain condition (duplicate id, malformed LINKS/Depends-On, unclosed fence)                   | existing entries naming S kept; S never newly added                                                           |
| MN24 | `bob relations reverse` touches T's mirror while S mentions T                                             | T's mention entry survives                                                                                    |
| MN25 | aliased link `[[#^t\|the old plan]]` in a child bullet                                                    | one mention; JS quote shows `⟦the old plan⟧`                                                                  |
| MN26 | a copy under an exact `_conflicts` segment mentions a live task | no mention source is indexed |

### Shared vectors

`tests/fixtures/task_mentions/vectors.json` is the single source of
truth. bob-plugins copies it byte-for-byte. Each vector carries:

- its MN id and input notes (`{"path": "text"}`);
- the expected **occurrence set** `[{source, target, count}]`, with
  `source` and `target` as `path#^id`, or `path:line` for id-less
  sources (both engines check this);
- JS-only fields `display`, `site`, and `excerpt` with `⟦…⟧`
  markers;
- optional Rust-only `mirror` (expected LINKED FROM lines per target)
  and `mints`.

The fixture covers at least MN1–MN12, MN21–MN23, and MN25, and
carries a `version` field. If an implementation disagrees with a
vector, fix this section and the fixture first in the same change.

## 20. Successor labels

A relation can be a standing offer without making its source Blocked.
The configured label `starts after` means that its source is offered
when its target is parked or completed. The stored edge stays on the
source's LINKS line; the target's generated mirror displays the inverse
`starts before` ([§10](#10-chips)). The inverse is presentation only:
typing or storing `starts before` never triggers an offer.

### SU1 The rule

A **successor label** is a label listed in `relations.successor_labels`.
An accepted edge `S starts after T` is a standing offer from S to T:
it never blocks, changes a status, or fires at relation commit. It is
read when a supported gesture parks or completes T, and then S may
appear as a selectable row in its own `relation` group. Offers never
link automatically. Picking S follows the ordinary successor pick
rules in [task-dependencies.md §12.18](task-dependencies.md#1218-relation-successors-starts-after).

**Bob never offers a task that an agent has.** That is an S with the
`#agent` tag, or with a linked agent that is not over yet. It starts by
itself, or it already has. This holds for every successor label, whether
or not the label also [holds agents](#24-agent-wait-labels).

### SU2 Config and label effects

```yaml
relations:
  cancel_labels: [duplicate of, superseded by]
  complete_labels: [implemented by, verified by]
  # Linking S with one of these labels to T offers S as a successor when T is
  # parked (left Pending, off today's plan) or done. Never blocks S; S is never
  # auto-linked. Empty offers nothing.
  successor_labels:
    - starts after
```

Each label is matched by `relation_label_key` (trim, collapse
whitespace, strip one trailing colon, lowercase). A label in more than
one of `cancel_labels`, `complete_labels`, and `successor_labels` has
no effect and is dropped from every list. A successor label may be in
[`agent_wait_labels`](#24-agent-wait-labels) too. The existing cancel/complete
overlap warning stays unchanged. An overlap involving successor labels
warns once:

```text
relations: “{label}” is in more than one of cancel_labels, complete_labels, successor_labels in <path>; it has no effect
```

The default `successor_labels` value is `[]`. Invalid config entries
warn and are skipped; they never make config loading fail. A configured
successor label is included in suggestions
and in `bob relations list -a` at zero uses, marked `configured`.
Hiding a label removes it from suggestions only and does not disable
matching or offers, per the accepted
relation-label-hide-is-suggestions-only policy.
An empty `successor_labels` list or `plan.link_unblocked: false`
disables successor offers and their source scan. This switch does not
change project or keep-moving offers.

### SU3 Source and target

The source is S, whose accepted LINKS entry resolves to target T. The
edge is read from LINKS, including staged text; the generated LINKED
FROM line is never an input. Matching uses the normalized relation
label key, and resolution follows the existing reconcile target rules
(same-note `[[#^id]]`, basename, or path). S and T must be different
tasks. Adding, changing, renaming, or deleting an edge only changes
future events; it never replays a past park or close.

### SU4 Events

An event is `(T, parked)` or `(T, done)`, computed during the gesture
and never stored. T is **parked** when an explicit hand-off leaves it
`[/]` Pending with no live Task Link in today's open Pomodoros, and T
had a live link before the gesture. T is **done** when a managed Done
gesture completes it. Every supported gesture, event exclusion,
baseline, batch rule, and pick destination is specified in
[task-dependencies.md §12.18](task-dependencies.md#1218-relation-successors-starts-after).
Capture `@route+id!` unlinking a Pending task ships in this release.
Obsidian unlink events ship in v1.1.

### SU5 Authoring indication

Indications are additive and never block a write.

| Surface | Indication |
| --- | --- |
| Label suggestions / relation list | `🪢 offers` / `🪢 offers source` |
| Capture-complete verdict | `🪢 Offers “‹S›” when “‹T›” is parked or done · never blocks`. When the label holds agents, the [words for a new link](#246-words) replace it |
| Source that an agent has | `“‹S›” already has an agent, so it is never offered`, as a hint, when the label holds no agents |
| Already-parked target | `“‹T›” is already parked — “‹S›” will be offered when it is done` |
| Already-closed target | `“‹T›” is already closed — nothing left to wait for` |
| Inverse spelling | `“‹typed›” never offers anything · to offer “‹X›” after this task, use ~~ with “‹label›”` |
| Add edge after target was released | `relation_successor_already_released`, with the matching caveat |
| Rename warning | `“‹label›” is a successor label in config.yml — update relations.successor_labels` |

A new task may be a source: offers are evaluated only when a later
gesture produces an event for its target.

### SU6 Authoring JSON

Fields are additive and omitted when no successor label is configured,
so output stays byte-identical. `capture-complete` rows gain
`offers_source: true` for configured keys; zero-use configured rows
gain `configured: true`. A successor-label (or inverse-spelling)
candidate also returns:

```json
"relation_successor": {
  "source": {"path": "agents.md", "block_id": "evaluate", "text": "Prepare evaluation prompt"},
  "target": {"path": "agents.md", "block_id": "implement", "text": "Send implementation prompt", "status_symbol": "/", "status_name": "In Progress"},
  "verdict": "offers",
  "message": "🪢 Offers “Prepare evaluation prompt” when “Send implementation prompt” is parked or done · never blocks"
}
```

`verdict` is `offers`, `already_parked`, or `already_closed`. The
response resolves only the two tasks and today's day text; it never
scans the vault. An inverse spelling sets `hint`, and so does a source
that an agent has; neither has a `verdict`. `capture-parse`
relation-label spans gain `offers_source: true`. Committed
`relation_updates[]` rows gain `offer_effect` with the same three
verdicts, or `has_agent`; a target already released at commit adds a
`relation_successor_already_released` warning, except for `has_agent`.
Nothing fires at commit. A label that holds agents also adds
[`agent_wait`](#new-links).
`bob relations list` JSON adds row field `offers_source` and top-level
`successor_labels`; its human header adds `· N offer`.

### SU7 Architecture and vectors

Rust policy lives with relation config and label effects. The Rust
policy exposes `RelationsConfig::label_effect(key) -> Option<LabelEffect>`
with `LabelEffect::{Cancel, Complete, Merge, Successor, CloseAfter}`.
`close_effect` omits `Successor` and `CloseAfter`. Inverse lookup reports both the
stored label and its effect through
`label_for_inverse(key) -> Option<(&str, LabelEffect)>`, so
`starts before` is available as an authoring hint without becoming an
effect label. The Rust capture
engine and Obsidian cycler each compute event offers from
current task and ledger text. Rust uses a fresh, batch-scoped LINKS
snapshot; Obsidian uses the ready live relation index and re-reads
candidate sources. Neither uses LINKED FROM or a persistent successor
cache. Missing or incomplete source data is reported as unavailable;
the gesture still succeeds without relation rows.

`tests/fixtures/relation_successor/vectors.json` is the shared source
for the successor rule, copy, config, and key vectors. Every SA row in
[task-dependencies.md §12.19](task-dependencies.md#1219-sa-relation-successor-vectors)
is either covered there or marked UI-only. bob-plugins copies this file
byte-for-byte; bob-cli is authoritative.

## 21. Merge labels

A **merge label** is a relation label in `relations.merge_labels`. Adding
one to a link between open tasks makes the source a requirement of the
target, copies its notes beneath that requirement and cancels the source.
Only a task can receive this kind of merge. [Explicit transfers](task-merge.md)
also support drawers and note destinations.

### ML1 The rule

Capture `~` / `~~` (CLI and Mac) and [`bob task relate`](#md9-bob-task-relate)
merge only when adding a link with a merge label or changing a link to
one. Repeating an unchanged link leaves even a reopened source alone.

In Obsidian's Links-to and Linked-from stages (`l` / `⇧L` → `⌃↵`), selecting
a merge label for an open source runs `bob task merge`. This includes counted
and marked batches. If all sources are closed, Bob only edits the links.

Reconcile, `bob relations rename`, direct edits to LINKS, mirrors, vault
sync and configuration changes never trigger a merge. Removing or
relabelling a link never undoes a merge.

### ML2 Config

The [Bob configuration](reference/configuration.md#relations) defaults to
`merge_labels: []`. The examples below assume `merged into` is configured.

```yaml
relations:
  cancel_labels: [duplicate of, superseded by]
  complete_labels: [implemented by, verified by]
  successor_labels:
    - starts after
  merge_labels: [merged into]
```

- **Effect.** `LabelEffect::Merge` joins Cancel, Complete, and Successor.
- **Matching** uses `relation_label_key`. `Merged  Into:` matches;
  `merges`, `merging into`, and `merge` do not. There is no substring or
  fuzzy matching.
- **Parsing fails toward fewer merges**, exactly like cancel labels:
  a missing key, `null`, or `[]` is a valid empty policy; a non-sequence
  value warns and yields an empty set; a non-string or illegal label entry
  warns and is skipped; entries that share a key collapse; a problem never
  becomes a `ConfigError` and never changes `linked_from_lines`.
- **Conflicts.** A merge label shared with `cancel_labels`, `complete_labels`,
  `successor_labels` or `agent_wait_labels` is dropped from every list with
  a warning. Only successor and agent wait labels may share a key. An invalid
  agent wait configuration also blocks `bob agents requests`.
- **Visibility.** Hidden and `||` one-off labels still merge when typed.
  `bob relations list -a` includes hidden labels and marks unused configured
  labels `configured`. Suggestions omit hidden labels and rank unused
  configured labels as zero-use rows.
- **Written label.** Capture `~` / `~~` and `bob task relate` use the selected
  label. For task and drawer targets, `>`, `<` and `bob task merge` (including
  Obsidian's merge action) use the first configured label. An empty list
  disables label-triggered merges. Explicit merges still write `merged into`.
  Filing an ordinary task into a note records the destination in the Cancel Log.
- **Dependents.** Merges always move dependents through the shared
  planner ([§23](#23-moving-dependents)); `dependents` is not accepted
  in `merge_labels`. A mapping that carries `dependents` is skipped
  whole (link only). Merge labels never carry `moves_dependents` and
  write no MOVED line in v1; their bytes, JSON, and copy stay
  identical.
- **Host-wide YAML**, like `linked_from_lines`. It never goes in the
  per-host label journal, and bob never edits `config.yml`.

### ML3 Which task merges

The source is always the task the label is phrased from: "S merged into
T" merges S into T.

| Gesture | Source S (merged and cancelled) | Target T (grows) |
| --- | --- | --- |
| Capture `Umbrella < @old+a` | picked existing task | the new umbrella task |
| `bob task relate -l "merged into" -t db:upgrade inbox:bench` | `inbox:bench` | `db:upgrade` |
| Task Card `l` → `⌃↵` | task under the cursor | picked task |
| Task Card `⇧L` → `⌃↵` | **picked task**, possibly in another note | task under the cursor |
| Capture <code>@note+id ~t:id&#124;"merged into"</code> | routed existing task | picked task |
| Capture <code>Umbrella ~~old:id&#124;"merged into"</code> | **picked existing task** | the new umbrella task |
| Capture <code>New task ~old:id&#124;"merged into"</code> | — refused `relation_merges_new_task` | — |
| Counted `N Ctrl+Shift+L` / marked rows | each source | one target (second Return if ≥2 merges) |

### ML4 What one commit writes

For an open source, [task merge](task-merge.md#2-the-fate-of-everything-a-merge-touches)
appends a requirement to T, redirects dependents, cancels S and removes
S's links from today's open Pomodoros. T can be offered in its place.
In the `bob task relate` example, the LINKS line on `inbox:bench` gains
`merged into [[db#^upgrade]]`. With `relations.linked_from_lines` enabled,
the LINKED FROM line on `db:upgrade` gains `[[inbox#^bench]] (merged into)`.

### ML5 Verdicts and edge cases

| Source state | Verdict | Effect |
| --- | --- | --- |
| Open: `[ ]` Ready, `[*]` Next, `[/]` In Progress, `[?]` Blocked | `merged` | link and merge (notes copy, dependents re-point, source cancels) |
| Same link and label repeated in capture or `bob task relate` | `unchanged` | no merge |
| Closed source, new or changed link to an open target | `already_closed` | link or relabel only, preserving the original date |
| Recurring (`is_recurring_task_line`) | `recurring` | refused before writing; merge-label rows disabled |
| `~` source is the task this capture item creates | `new_task` | refused `relation_merges_new_task`, with a `~~` hint |
| Item also completes, starts, Pomodoro-links, or adds `&` / `*` to S | `conflict` | refused `relation_merge_conflicts_with_item_action` |
| One commit both merges and cancels or completes the same S | `conflict` | refused `relation_close_effects_conflict` |

More edge cases:

- **Relabel from one merge label to another** on an already-merged S:
  relabel only.
- **Relabel away, or unlink:** S stays Cancelled. The nav notice says
  `stays Cancelled · reopen with Alt+]`.
- **Closed target.** A merge requires an open target. Bob refuses a
  Done or Cancelled target with `merge_target_closed`.
- **Midnight rollover or a config change between cue and commit:**
  re-plan at commit. If the consequence changed, nav writes nothing and
  re-renders for a fresh Return. Capture always plans at commit, so its
  result reports what happened.
- **S or T without a `^block-id`:** in the nav stages, Return runs the §5
  new-block-ID prompt for each id-less task before the preview, because
  `bob task merge` addresses tasks as `note:block-id`.

### ML6 Equivalences

- For two open tasks with no existing link and the configuration above,
  `@inbox+bench ~db:upgrade|"merged into"` and `@inbox+bench > @db+upgrade`
  both merge `bench` into `upgrade`.
- `Umbrella ~~old:a|"merged into"` creates the umbrella task and folds
  `old:a` into it.
- `Umbrella < @old+a` performs the same merge even with an empty label
  list. The explicit [merge-in rules](reference/capture-syntax.md#merge-in) apply.
- `New task ~old:a|"merged into"` is refused as `relation_merges_new_task`,
  because it would be born merged (mirroring cancel's `new_task`
  verdict).
- A merge label with the item's own `&`/`*` on the source is refused like
  the corresponding cancel conflict.

### ML7 The indication

| Where | Text |
| --- | --- |
| Row meta (nav) / capsule (Mac) / `relations list` / zsh | `⤵ merges` / `arrow.triangle.merge merges` / `⤵ merges source` / `N links · merges source` |
| Live sentence (nav, Mac) | `⤵ {S} — {label} → {T}`, source dimmed |
| Verdict `merged` | `⤵ Merges “{S}” into “{T}”` |
| Consequence strip (nav) | `⤵ Merges “{S}” into “{T}” · copies N notes · cancels “{S}” · N dependent(s) now wait on “{T}” · offers “{T}” under ENTRY` |
| Return hint (nav) | `↵ link & merge` |
| Verdict `already_closed` (muted) | `Already Cancelled · link only` |
| Verdict `recurring` (disabled row) | `“{S}” repeats — merge it by hand first` |
| Verdict `new_task` (disabled row, refusal) | `“{S}” is new — it would be born merged · to fold “{T}”, use ~~` |
| Rename warning | `“{label}” is a merge label in config.yml — update relations.merge_labels` |
| Prompt subtitle | `⤵ Merging needs an ID · 1 of 2 · line N` |
| Mac submit hint | `Capture & merge {N} task(s)` |

### ML8 Contracts

`capture-parse`, `capture-complete` and `relations list` use schema 1.
`capture` itself is unversioned. Inapplicable merge fields are omitted.

- **`capture-complete`, `relation_label` context:**
  - Rows gain `merges_source: true` for configured keys, and the shared
    `configured: true` on overlay rows.
  - A merge-label row gets the existing `disabled_reason` when the verdict
    is `recurring` or `new_task`.
  - The response gains
    `relation_merge: {source: {path, block_id?, text}, verdict: "merged"|"already_closed"|"recurring"|"new_task", message, hint?}`.
    It is present only when at least one merge label is configured. It
    resolves only the token's source and never scans the vault. It sits
    beside `relation_cancel` and `relation_complete` when those kinds are
    configured.
- **`capture-parse`:** relation-label spans gain `merges_source: true`.
- **`capture` (dry run and commit), per item:**
  - `merges[]` carries the `MergeRecord` JSON of
    [Merge tasks into a task, drawer, or section](task-merge.md#9-command-line).
  - `relation_updates[]` rows gain `merge_effect: "merged"|"already_closed"`.
  - Offers join top-level `pull_in` and its numbering.
  - Refusal codes: `relation_merges_new_task`,
    `relation_merges_recurring_task`,
    `relation_merge_conflicts_with_item_action`,
    `relation_close_effects_conflict`.
- **`bob relations list`:** JSON rows gain `merges_source`, and the top
  level gains `merge_labels?` (a count); the human header gains `· N merge`;
  rows read `⤵ merges source`.

### ML vector index

| ID | Pins | Representative cases |
| --- | --- | --- |
| ML1 | rule | every ML5 row; every ML1 never path; the ML3 table |
| ML2 | config | missing, `null`, `[]`, scalar, mapping, non-string, illegal label, duplicate keys, a key in two effect lists (dropped from both) |
| ML3 | key | case/spacing/colon; inverses; substrings |
| ML4 | capture `~` merge | task source merges through the engine; T grows, S retires |
| ML5 | capture `~~` umbrella | new umbrella task folds the picked task into it |
| ML6 | `new_task` refusal | `New task ~old:a` refused with a `~~` hint; vault byte-identical |
| ML7 | already-closed | closed S gains the relation only (`already_closed`) |
| ML8 | conflict | item `&`/`*` on S refused; merge plus cancel/complete refused |

## 22. Plain links and dependencies

> [!NOTE] Every writer in the table below implements this contract: the
> reconcile fold, capture absorption, merge pruning, capture-complete tie
> fields, and the nav tie planner, writer, and keys. The Rust byte-exact
> drop lives in `src/native/task_relations/ties.rs`
> (`drop_plain_link_entries`), pinned by the PT drop vectors below; its
> test-only `PairTies` classification pins the PT pair vectors that the
> nav `classifyPairTies` twin also runs.

### 22.1 Vocabulary

- **Plain link:** a LINKS entry with no label. An alias label counts as
  a label (LK5).
- **Labelled relation:** any LINKS entry with a label.
- **Tie:** the exclusive relationship between two tasks: a dependency
  or a plain link, in either direction.
- **Absorb:** adding a dependency removes the pair's plain links.
- **Release:** turning a dependency back into a plain link.
- **Reverse:** swapping which task waits on which.

### 22.2 Invariant

`D(A,B)` means A's Depends-On names B. `P(A,B)` means A's LINKS line
holds a plain entry for B.

```text
Forbidden on LINKS lines of open tasks in writable notes:
    (D(A,B) or D(B,A)) and (P(A,B) or P(B,A))
Always legal: labelled relations beside a dependency; mentions (M7 unchanged).
```

The rule is structural, not keyed on status. A dependency on a
completed prerequisite, or one whose Depends-On line sits in an
archived note, still ties the pair.

### 22.3 Writable scope and protected history

The fold and the writers drop plain entries only on the LINKS line of
an **open** task in an **active, writable, non-quiet-deferred** note.
They never auto-edit:

- `done/` or the previous daily note;
- a closed task's own lines;
- anything Bob is unsure about: malformed Depends-On or LINKS lines,
  duplicate block ids, uncertain dependents, quiet-deferred notes;
- an unresolved target.

### 22.4 Asymmetry

Adding a dependency absorbs a plain link in every writer. That loses
nothing. Releasing a dependency can unblock a task, possibly not the
one on screen, or a whole `^prj` project. So only an explicit Obsidian
stage gesture releases, and only after its consequence is on screen.
Capture, agents, hand edits, and reconcile never release.

### 22.5 Writer table

| Writer | Dependency added over a plain link | Plain link added over a dependency |
| --- | --- | --- |
| Nav Depends on / Blocks ↵, counted, marked, plugin api | absorb, same gesture | — |
| Nav ⌃B / ⌃⇧B (any stage) | absorb (and reverse an opposite dependency) | — |
| Nav ⌃L (and ⌃⇧L) / Links or Linked-from ↵ on a ⇄ row | — | release: chord commits on one press, ↵ arms a second press |
| Nav ⌃↵ label stage, empty label | — | refused while a dependency ties the pair |
| Capture `&` / `*` | absorb in the same all-or-nothing write | — |
| Capture plain `~` / `~~` | — | reported no-op (`subsumed_by: "dependency"`) |
| Capture `&T ~T` in one item | teaching error | teaching error |
| `bob task merge` repoint | prune in the merge transaction | — |
| `bob task reconcile` | fold: dependency wins, reported | — |
| Hand edits | reconcile folds; nav shows one notice | reconcile folds; nav shows one notice |

### 22.6 Key grammar

Inside any of the four Task Card stages (Depends on, Blocks, Links,
Linked from), Ctrl plus a Task Card key **sets the pair's tie** to that
relationship: ⌃B waits on it, ⌃⇧B it waits on this task, ⌃L plain link
out, ⌃⇧L plain link here. ↵ keeps each stage's native meaning and
converts on ⇄ rows. Stage detail — pills, ⇄ badges, tie bands,
subtitles, consequence strips, footers, arming, guards, and notices —
lives in `docs/task-dependencies.md` §6 and §15 and in the
bob-navigation-hotkeys plugin docs.

### 22.7 JSON fields and row shapes

Every addition is additive; every `schema_version` stays 1.

- **Reconcile / merge `absorbed_plain_links[]`:**
  `{path, line, source, target, dependency}`, where `dependency` is
  `"source_waits_on_target"` or `"target_waits_on_source"`. Endpoints
  are `{path, line, block_id?, text}`.
- **Capture, per item:** `absorbed_plain_links[]` with the same row
  shape (omitted when empty); `relation_updates[]` rows gain
  `subsumed_by` (`"dependency"`, omitted otherwise).
- A dependency-tied plain relation adds a
  `plain_link_subsumed_by_dependency` warning with the teaching message;
  a same-item dependency/plain-link overlap refuses with
  `dependency_and_plain_link`. Labelled relations are exempt.
- **Capture-complete:** relation candidates gain
  `dependency_tie: "prerequisite" | "dependent"` (omitted when none;
  `also_prerequisite` stays as a deprecated alias); `&` / `*`
  candidates gain `plain_link: "to" | "from" | "both"` (omitted when
  none).

### 22.8 Conformance vectors

The executable cases live in
`tests/fixtures/plain_link_ties/vectors.json` (`drop` and `pair`
groups). Rust runs every vector in
`src/native/task_relations/ties.rs`; the nav planner mirrors them byte
for byte. PT22 and up are JS-only planner vectors defined by the
nav-tie-planner phase (chords against each tie state, ⌃L with a
labelled entry, ⌃L over an existing reverse plain, reversals, and
eligibility refusals).

| # | Input | Outcome |
| --- | --- | --- |
| PT1 | `🪢 **LINKS:** [[#^a]]`, drop ^a | line deleted |
| PT2 | `[[#^a]] • see [[#^b]]`, drop ^a | `see [[#^b]]` |
| PT3 | `see [[#^b]] • [[#^a]]`, drop ^a | `see [[#^b]]` |
| PT4 | `see [[#^b]] • [[#^a]] • also [[#^c]]`, drop ^a | `see [[#^b]] • also [[#^c]]` |
| PT5 | `follow-up of [[#^a]]`, drop ^a | unchanged (labelled) |
| PT6 | `[[#^a\|merged into]]`, drop ^a | unchanged (alias label, LK5) |
| PT7 | `see [[#^a]] • [[#^a]]`, drop ^a | `see [[#^a]]` (only the plain LK8 duplicate goes) |
| PT8 | `~~[[#^a]]~~ • see [[#^b]]`, drop ^a | struck plain entry dropped |
| PT8b | `![[#^a]] • see [[#^b]]`, drop ^a | embedded plain entry dropped |
| PT9 | `[[#^a]], see [[#^b]]`, drop ^a | entry plus its own separator dropped; all other bytes kept |
| PT9b | `[[#^a]] · see [[#^b]]`, drop ^a | entry plus its own separator dropped; all other bytes kept |
| PT9c | `[[#^a]] see [[#^b]]`, drop ^a | entry plus its own separator dropped; all other bytes kept |
| PT10 | `[[#^a]] • [[other#^a]]`, drop only `other#^a` | `[[#^a]]` kept; matched by resolved path + id |
| PT11 | malformed `[[#^a]] until Friday`, drop ^a | untouched |
| PT12 | 4-space child indent, CRLF, no final newline | indent and line ending preserved |
| PT12b | `\r`-terminated line, drop a non-first entry | entry plus its own separator dropped; the trailing `\r` is kept |
| PT12c | `\r`-terminated line, drop the only entry | line deleted |
| PT13 | none | untied, nothing to drop |
| PT14 | plain O→X | `plain_out`, nothing to drop |
| PT15 | plain X→O | `plain_in`, nothing to drop |
| PT16 | O waits on X | `depends_out`, nothing to drop |
| PT17 | X waits on O | `depends_in`, nothing to drop |
| PT18 | O waits on X and O plain X | `depends_out`, drop O's entry |
| PT19 | O waits on X and X plain O (the live `bob.md` shape) | `depends_out`, drop X's entry |
| PT20 | O waits on X and O labelled X | `depends_out`, legal |
| PT21 | O waits on X, O labelled X, and O plain X | `depends_out`, drop the plain entry only |
| PT22 | ⌃B on untied | change: add owner-waits |
| PT23 | ⌃B on plain_out | change: add, absorb the owner's plain entry |
| PT24 | ⌃B on plain_in | change: add, absorb the other's plain entry |
| PT25 | ⌃B on depends_out | noop "Already waits on it" |
| PT26 | ⌃B on depends_in | change: reversal (add owner-waits, remove other-waits) |
| PT27 | ⌃⇧B on depends_out | change: reversal (add other-waits, remove owner-waits) |
| PT28 | ⌃L on depends_out with plain O→X | change: release, no plain add |
| PT29 | ⌃L with a labelled O→X entry | change: release only, label kept |
| PT30 | ⌃L over an existing reverse plain | noop |
| PT31 | ⌃L over an existing reverse labelled entry | noop |
| PT32 | ⌃L on untied | change: add plain O→X |
| PT33 | ⌃⇧L on untied | change: add plain X→O |
| PT34 | reversal through a third task | refuse would-create-cycle |
| PT35 | closed prerequisite | refuse target-closed |
| PT36 | archived prerequisite (done/ path) | refuse target-archived |
| PT37 | daily-note Event Task prerequisite | refuse event-task |
| PT38 | done prerequisite | change, status unchanged |
| PT39 | closed owner | refuse owner-closed |

## 23. Moving dependents

A **moving label** is a cancel or complete relation label whose
configured policy is `dependents: move`. Committing one through an
explicit relation gesture hands the source task's open dependents to
the target **before** the source closes, and records every move on the
closed source as a frozen `🧱 **MOVED:**` line.

*Status: implemented in bob, Mac Capture, and the Obsidian plugins;
chezmoi enables `dependents: move` for `duplicate of`,
`superseded by`, `implemented by`, `verified by`, and `extended by`.*

### MD1 The rule

*Status: implemented.*

When an explicit relation gesture closes S through a label whose
policy is `dependents: move`, every open task waiting on S waits on T
instead, **before** S closes. A dependent that cannot wait on T stays
on S and is freed by the close exactly as today. Nothing ever moves
back.

- **What moves.** Only S's open *dependents*: open tasks whose
  accepted Depends-On line names S. S keeps its own prerequisites,
  notes, dates, logs, and closed history.
- **When it fires.** Once, at the commit of an explicit gesture,
  exactly like [CL1](#cl1-the-rule) / [CP1](#cp1-the-rule):
  capture `~` / `~~` (CLI and Mac); the nav Links-to and Linked-from
  stages, including counted and marked batches; and `bob task relate`
  ([MD9](#md9-bob-task-relate)).
- **It never fires on** reconcile, `bob relations rename`, hand or
  agent edits of LINKS, unlink, relabel *away*, mirrors, vault sync,
  config changes, or an `Unchanged` re-add. It fires on relabel
  *into* a moving label. An already-closed S gets the link only and
  moves nothing. Reopening S never pulls dependents back.
- **Order.** Moves land in the same staged batch as the close, before
  the close is planned, following merge's MG9. Recovery therefore
  never sees a moved dependent: there is no transient unblock, no
  `[unblocked::]`, and no TICKLER. Write order is T, then dependents,
  then S last, so a partial failure leaves S open: visible
  duplication, never a lost obligation.
- **S's own outcome is unchanged.** A moving label changes S's task
  line exactly as the plain label would. A dependent can never make a
  close fail.

### MD2 Config

*Status: implemented. Chezmoi enables `dependents: move` for
`duplicate of`, `superseded by`, `implemented by`, `verified by`, and
`extended by`.*

The long-form grammar lives on the existing lists. [CL2](#cl2-config)
and [CP2](#cp2-config) own matching, overlap, hide-is-not-disable,
catalog overlay, and host-wide YAML. This subsection pins the
moving-label sample and the `dependents` policy. Only an explicit add
or relabel of S's link into one of these managed mappings moves
dependents; bare-string entries free them.

```yaml
relations:
  cancel_labels:
    - label: duplicate of
      dependents: move
    - label: superseded by
      dependents: move
    - label: obsoleted by
      dependents: free
  complete_labels:
    - label: implemented by
      dependents: move
    - label: verified by
      dependents: move
    - label: extended by
      dependents: move
  successor_labels: [starts after]
  merge_labels: [merged into]   # merges always move dependents
```

- **Policy.** `dependents: free` is today's close: dependents recover
  as CL4 / CP4. `dependents: move` is this section. A bare string
  means `free`, so every existing config parses byte-for-byte as
  today.
- **Where `dependents` is legal.** Only `cancel_labels` and
  `complete_labels`. [ML2](#ml2-config) rejects it on `merge_labels`;
  successor lists reject it the same way. Merges always move
  dependents through the same planner, with merge's refusing
  policies; they write no MOVED line in v1 and never carry
  `moves_dependents`.
- **Hide is not disable.** A hidden moving label still moves
  (`relation-label-hide-is-suggestions-only`).
- **Rename never fires effects.** `bob relations rename` warns that a
  moving label's config needs updating ([MD6](#md6-indication)).
- **Rollout.** Rust and JS parsers older than this section skip any
  mapping with `expected a string`. An outdated bob or plugin
  therefore makes a long-form label link-only. Chezmoi enabled the
  labels only after every surface shipped, so that cannot close and
  free.

### MD3 Target eligibility and fates

*Status: implemented.*

T can hold dependents only when it is open, writable (not the
previous daily note), not in `done/`, and not an Event Task.
Otherwise `target_verdict` is not `accepts`, every dependent stays
and is freed, and an amber caveat names why.

`stayed[].reason` codes are final:

| Dependent D | Fate | `reason` |
| --- | --- | --- |
| Open, writable, accepted Depends-On, no cycle | **moves**: S's link becomes T's canonical link and `[dependsOn::]` is rebuilt as reconcile R1/R4 would, using each target's existing `[id::]`; D leaves S's BLOCKS line and joins T's; T gains `[id::]` if missing | — |
| D already waits on both S and T | moves, deduplicated to one T edge, and still listed as moved | — |
| D **is** T (verification waits on implementation) | stays, freed | `is_target` |
| T already waits on D, directly or through a chain, against the whole proposed batch graph | stays, freed | `cycle` |
| The edge D → T would be project-internal (T is D's own `^prj` or one of its project descendants, or D is a `^prj` and T is inside its project) | stays, freed | `project_internal` |
| T cannot hold dependents | stays, freed | `target_unavailable` |
| Malformed or uncertain Depends-On line, or links that do not match their spans | untouched byte-for-byte; warned | `malformed_line` |
| D in the read-only previous daily note | untouched; warned | `read_only` |
| D has no `^block-id` | moves; an id is **minted** in the batch, as BLOCKS writers and capture `&` do | — |
| Closed D | never touched or listed | — |

**Further rules.**

- **Fan-out.** When one S is closed by moving edges to two targets,
  edges are processed in authored order and each proposal is
  cycle-checked against the graph that already includes earlier
  proposals. D waits on every target that can accept it.
- **Several sources** that move to one T deduplicate D to one T edge.
- **Plain links.** A moved (D, T) pair absorbs any plain LINKS entry
  between them, as MG21 does. Labelled relations stay.
- **Projects.** A `^prj` dependent's own S link moves once. Residents
  are never given manufactured T links.
- **S is a `^prj`.** Only authored incoming edges move, and residents
  keep today's close behavior.
- **Tree close.** For `!`-style tree completes, only S's own
  dependents move. Embedded subtasks free their dependents as today;
  this is a documented v1 limit.
- **`~~` with a new target.** Dependents move onto the task the
  capture creates. Multi-item drafts plan over earlier items' staged
  results, so a chain S1 → S2 → S3 lands on S3.
- **What a move writes.** D's Depends-On line, D's `[dependsOn::]`,
  D's minted `^id`, T's BLOCKS line and `[id::]`, S's BLOCKS line,
  and S's MOVED line. That is all. A move never changes a status,
  lane, tag, freshness, schedule, priority, or Task Link.

### MD4 What one commit writes

*Status: implemented.*

One staged, preimage-checked batch, in this order:

1. **T.** Stamp `[id::]` if missing. Add each moved D to T's BLOCKS
   line. Absorb plain LINKS entries between each moved (D, T) pair.
2. **Dependents.** For each moved D: replace S's canonical link with
   T's on the accepted Depends-On line, rebuild `[dependsOn::]` as
   reconcile R1/R4 would, using each target's existing `[id::]`, and
   mint `^id` when D has none. Stayed dependents are left for the
   close's ordinary recovery. Malformed and previous-daily
   dependents are untouched.
3. **S last.** The LINKS add or relabel, the cancel or complete of
   [CL4](#cl4-what-one-commit-writes) / [CP4](#cp4-what-one-commit-writes),
   S's BLOCKS line with moved D removed (deleted when empty), and one
   frozen MOVED line per target that received at least one moved
   dependent.

S's task-line bytes under a moving label equal those under the plain
label (invariant 6). A dependent can never make this close fail.

### MD5 The MOVED record

*Status: implemented. The
grammar, slot, freeze, and chip also live in
[task-dependencies.md §14.17](task-dependencies.md#1417-moved-lines).*

```markdown
- [-] #task Ship v1 via REST [cancelled:: 2026-11-30] ^rest
  - ⛓️ **DEPENDS ON:** [[#^api-design]]
  - 🧱 **BLOCKS:** [[#^rest-load-test]]
  - 🧱 **MOVED:** [[#^mobile-app]] • [[docs#^api-guide]] → [[#^graphql]]
  - 🪢 **LINKS:** superseded by [[#^graphql]]
```

The block reads top to bottom: what S waited on, what its close
freed, what it handed on, and why. The frozen BLOCKS line already
means "was blocking, then freed" (its chip says `✓ freed N`), so
reusing it for moved tasks would lie. When every dependent moves,
S's BLOCKS line is removed by the move itself and only MOVED remains.

- **Writer form:** `<indent>- 🧱 **MOVED:** <dep> • <dep> → <target>`.
  `🧱` is U+1F9F1 with no VS16. `•` is U+2022 and `→` is U+2192, each
  with one space on both sides. There is exactly one target per line.
  A fan-out writes one line per target, in authored order, each
  listing exactly the dependents that now wait on that target, so
  every line is always true.
- **Links:** canonical from S's note (`canonical_link`). Dependents
  are sorted in BK21 order.
- **Reader tolerance:** `·` or `,` separators, `->` for `→`, and
  aliased, struck, or embedded links.
- **Not a line:** a lowercase label, or a fenced, nested,
  blockquoted, or marker-less row.
- **Malformed:** a missing arrow, an empty side, or prose after the
  links. A malformed line is still a managed line for exclusion
  purposes; every verdict except not-a-line counts.
- **Slot:** after the last BLOCKS subtree; else after the Depends-On
  subtree; else the Depends-On slot (first child, or after a leading
  Cancel Log and [answer](task-anatomy.md#answer)). A later line, from a fan-out or a
  reopen-and-re-close, goes after the last existing MOVED line. The
  LINKS slot rule ([§4](#4-slot-and-order)) extends to "after the
  last subtree of Cancel Log, answer, Depends-On, BLOCKS, MOVED, or legacy
  Sub-projects". Existing lines are never moved.
- **Frozen:** written once by the closing commit. Reconcile and every
  writer leave it alone. `bob task archive`, `bob task move`, and
  Ctrl+Shift+M rebase its links like any managed line. `bob relations
  rename` never touches it, because it carries no label. The
  membership is a snapshot of the event: if T later hands off to U,
  S still says T.
- **Closed registry.** Rejected by Task Link and Pomodoro scanners,
  section titles, drawer detection, the plan budget, completable
  sightings, and the Depends-On, BLOCKS, LINKS, LINKED FROM,
  Sub-projects, Schedule, Work, Rotten, and Cancel Log parsers.
  Their parsers never claim it. Tree close and strike/restore never
  touch it. Mentions rule [M2](#192-what-counts-m1m8) exempts its
  links. Ctrl+Shift+Enter on it is refused with
  `🧱 MOVED is a record of a closing label · it changes no dependencies`.
  Ctrl+Enter or Alt+] on one of its links acts root-only.
- **Invariant 5:** deleting every MOVED line changes no blocking,
  promotion, offer, field, or edge. Nothing reads it as input.

### MD6 Indication

*Status: implemented across Rust capture rows and summary, the
`capture-complete` estimate suffix, zsh completion, Mac Capture, and the
Obsidian plugins; the `copy` vectors pin them.*

Name the tasks, add one ⛓ clause to the existing ⊘/✓ sentence, and
stay calm. ⛓ is already merge's dependency glyph, and colour never
carries meaning alone. Never say "unblocked" or "freed" about a
moved task. `{S}`, `{T}`, and `{D}` are task texts. Plurals follow
the count.

| Where | Copy |
| --- | --- |
| Row meta (nav) | `⊘ cancels · ⛓ moves dependents` / `✓ completes · ⛓ moves dependents` |
| `bob relations list` row / header | `⊘ cancels source · ⛓ moves dependents`; header adds `· N move` |
| zsh label completion | `N links · cancels source · moves dependents` |
| Mac capsule | the existing effect capsule plus a second `moves dependents` capsule |
| capture-complete verdict suffix (estimate from S's BLOCKS line minus T; only when k ≥ 1) | `· ⛓ moves {k} dependent(s) to “{T}”` |
| Consequence strip (nav, cancel) | `⊘ Cancels “{S}” · ⛓ {k} dependent(s) now wait on “{T}” · removes its links from today's open Pomodoros` |
| Consequence strip (nav, complete) | `✓ Completes “{S}” · ⛓ {k} dependent(s) now wait on “{T}” · offers successors` |
| Stay suffixes | `· 1 freed (it is “{T}”)` / `· {n} freed (“{T}” waits on it)` / `· {n} freed (shares a project with “{T}”)` |
| Target unavailable (amber) | `“{T}” is {Status} · nothing to wait on · {n} dependent(s) are freed` (Event Task: `“{T}” is a calendar event · …`) |
| Capture row, moved (bob-authored) | `⛓ “{D}” now waits on “{T}”`; dry run `⛓ “{D}” would wait on “{T}”` |
| Capture row, stayed | `🔓 “{D}” freed · it is “{T}”` / `🔓 “{D}” freed · “{T}” waits on it` / `🔓 “{D}” freed · it shares a project with “{T}”` |
| Capture row, untouched (warning) | `⚠ “{D}” not moved · its DEPENDS ON line is malformed` / `· it is in the read-only previous daily note` |
| Summary clause on the ⊘/✓ row | `· moved {k} dependent(s) to “{T}”`; dry run `would move` |
| Return hint (nav) | `↵ link, move deps & cancel` / `↵ link, move deps & complete` |
| Batch banner (nav) | `⊘ Cancels {N} tasks · ⛓ moves {k} dependents — ↵ again to confirm` (the ✓ and mixed forms follow CP6) |
| Notice (nav) | `🪢 {S} — {label} → {T} · ⊘ cancelled · ⛓ moved {k} to “{T}”` |
| Reopen notice (cycler, task with MOVED lines) | appends `· its {n} moved dependents keep waiting on “{T}”` |
| Mobile refusal | `⛓ moving dependents needs the desktop app` |
| Rename warning | `“{label}” is a cancel label that moves dependents in config.yml — update relations.cancel_labels` (complete variant analogous) |
| Mac submit-hint suffix | `· move {k} dependent(s)` |
| Ctrl+Shift+Enter on a MOVED line | `🧱 MOVED is a record of a closing label · it changes no dependencies` |
| Links-to with more than one target and a moving label | `⛓ moving dependents needs one target · relate them one at a time` |
| Missing ledger `api.taskRelate` | `Update Bob Ledger Tools to move dependents` |
| bob without `task relate` | `Update bob to move dependents` |

The capture-complete estimate never scans the vault: it reads S's
BLOCKS line only, minus T when T is listed there.

### MD7 Contracts

*Status: implemented for `capture`, `capture-parse`, `capture-complete`,
`bob relations list`, and `bob task relate`.*

All additions are additive, every `schema_version` stays 1, and every
new field is omitted when it does not apply, so output with no moving
label stays byte-identical. Names below are final.

- **`capture-complete`, `relation_label` rows** gain
  `moves_dependents: true`.
  - `relation_cancel` and `relation_complete` gain
    `dependents_estimate: k` (only for a moving label), and their
    `message` gains the estimate suffix.
  - It still never scans the vault.
- **`capture-parse`:** relation-label spans gain
  `moves_dependents: true`.
- **`capture` (dry run and commit):** `relation_cancels[]` and
  `relation_completes[]` rows gain `dependents` when the label moves:

  ```json
  {"target_verdict": "accepts|closed|archived|event_task|read_only",
   "moved": [{"path": "", "line": 1, "block_id": "", "text": "",
              "target": {"path": "", "block_id": "", "text": ""},
              "minted_block_id": true,
              "message": ""}],
   "stayed": [{"path": "", "line": 1, "block_id": "", "text": "",
               "reason": "is_target", "message": ""}],
   "moved_lines": ["<exact MOVED line text written on S>"],
   "message": "<summary clause>"}
  ```

  - `minted_block_id` is present and true only when this commit
    minted D's `^id`.
  - `warnings[]` gains `{code: "relation_dependent_not_moved", message}`
    for `malformed_line` and `read_only`.
  - Task blocks for moved dependents use the new role
    `moved_dependent`. Never use `moved`, which the Mac treats as a
    transfer.
- **`bob relations list`:** rows gain `moves_dependents`, and the top
  level gains `moving_labels?` (a count).
- **`bob task relate`:** [MD9](#md9-bob-task-relate). Its relation
  rows reuse capture's row shapes exactly.

### MD8 Architecture and atomicity

*Status: Rust planner, capture composition, `bob task relate`, and
Obsidian moving-label delegation are implemented with staged,
preimage-checked atomicity. Mac remains a thin renderer of bob's flags
and strings.*

1. **One Rust planner** extracted from
   `src/native/task_merge/retirement.rs` into
   `src/native/dependent_moves/`, with policy knobs
   `on_cycle: Refuse | Stay`, `missing_id: Refuse | Mint`, and
   `record: bool` (write MOVED lines). Merge uses
   `Refuse/Refuse/false` and stays byte-identical. Labels use
   `Stay/Mint/true`. Preview, counts, MOVED lines, and JSON all
   derive from this one plan.
2. **Capture** composes it in `src/native/capture/relations_close.rs`
   before `plan_relation_cancels` / `plan_relation_completes`, over
   the guarded staged snapshot (`load_staged_snapshot`, as
   `relations_merge.rs` does).
3. **`bob task relate`** is a scriptable, explicit relation gesture.
   It uses merge's command shell and reuses capture's relation and
   close composition. It is never a third implementation.
4. **Obsidian** keeps its JS cancel and complete paths for closes
   where nothing would move. When a moving label would move at least
   one dependent other than T, it delegates the whole gesture to
   `bob task relate`, mirroring the shipped merge-label delegation.
   Mobile refuses only that case. On Return, nav previews through
   bob. If bob's authoritative moved count differs from the strip's
   reverse-index estimate, nav writes nothing and re-renders the
   strip with bob's named list for a fresh Return (CL5). Links-to
   batches with a moving label and more than one target are refused
   with the MD6 line. Missing `api.taskRelate` or a bob without
   `task relate` disables the row; nothing closes; there is never a
   fallback to a plain close-and-free. Delegated completes use `!`
   semantics, which strike scoped Task Links at once, where
   Ctrl+Enter leaves them for reconcile.
5. **Mac** renders bob's flags and strings
   (`mac-capture-is-a-thin-client`).
6. **Shared vectors:**
   `tests/fixtures/dependent_moves/vectors.json` (sections `config`,
   `rule`, `moved_line`, `copy`). bob-cli is authoritative and
   bob-plugins copies it byte-for-byte.

**Atomicity, stated honestly:**

- Capture is one staged, preimage-checked batch. Write order is T,
  then dependents, then S last.
- Nav, when nothing would move: today's JS cancel or complete path,
  byte-for-byte.
- Nav, when something would move: one `bob task relate` preview then
  commit, with one guarded Undo ("Undo relate") and
  `settleReviewOrigin` advancing the walk exactly once.
- Mac decides nothing.

**Invariants** (each is a test, in the phase named):

1. A moving close followed by `bob task reconcile --dry-run` reports
   zero changes (capture).
2. No moved dependent is ever transiently unblocked: no
   `[unblocked::]`, and its status stays Blocked (capture).
3. `--dry-run` equals the commit except for dry-run and commit
   fields, and an `Unchanged` re-run writes nothing (capture,
   relate).
4. On a closed S, the frozen BLOCKS line plus the MOVED lines list
   exactly S's open dependents at close (planner).
5. Deleting every MOVED line changes no blocking, promotion, offer,
   field, or edge, and reconcile stays a no-op (moved-line).
6. S's task-line bytes under a moving label equal those under the
   plain label (capture).

### MD9 `bob task relate`

*Status: implemented.*

`bob task relate` joins the [CL1](#cl1-the-rule) / [CP1](#cp1-the-rule)
explicit-gesture list. It is registered in the `bob task` group
alphabetically, between `reconcile` and `rename-drawer`. Membership
rule: commands that rewrite task lines across the whole vault.

```text
bob task relate [-d] [-f human|json] [-h] [-l LABEL] [-o] [-p PICKS] [-r SECONDS] -t TASK SOURCE...
  -d, --dry-run         Plan and print only; never lock, sync, or write
  -f, --format          human (default) or json
  -l, --label           Relation label; omit for a plain link
  -o, --offline         Skip both sync cycles; commit locally without pushing
  -p, --pull-in         all, none, or a comma list of offer numbers and keys
  -r, --retry-timeout   Lock wait and re-plan budget (default 60)
  -t, --to              The target task (note:block-id or [[note#^block-id]])
  SOURCE...             Source task locators in typed order
```

Semantics: each SOURCE gains (or is relabelled to) `LABEL → TARGET`
on its LINKS line, and every configured label effect fires exactly as
capture `@SOURCE ~TARGET|"LABEL"` would: cancel, complete, merge,
moves, successor indications, mirrors, prune, recovery, and offers. A
plain relation is used when `--label` is omitted. Sources are planned as
one authored-order capture batch, so staged earlier items and numbered
offers match the equivalent multi-item capture draft.

**Hard constraint:** for any vault and edge set, relate's written
bytes and relation JSON rows equal capture's for the equivalent
draft.

- **Shell:** `bob task relate` uses the `TaskCommandShell` pattern from
  `src/native/task_merge/command.rs`: maintenance lock, pre-sync,
  bounded re-planning, guarded staged writes, one commit
  (`bob task relate: “{S}” {label} “{T}”`, with `+N` for batches),
  post-sync, and the `--offline` / `not_a_worktree` modes. A live
  project cancel runs the lifecycle settle under the same lock after
  the relation commit, and can make a second scoped commit for the
  cascade. A dry-run bypasses the shell and writer.
- **JSON:** `schema_version: 1`, `dry_run`, `relation_updates[]`,
  `relation_cancels[]`, `relation_completes[]`, `merges[]`,
  `pull_in` (offers, numbered as capture numbers them),
  `warnings[]`, `commit`, `pre_sync`, `post_sync`,
  `applied` (files actually written), `planned_paths` (vault-relative
  paths from the prepared write plan; `[]` when there is no plan),
  `write_images` (`{path, before_sha256, after_sha256}` for each
  planned path, lowercase SHA-256 of the exact planned bytes, `null`
  for a missing file), and `error {stage, code, message}`. The images
  come from the `WritePlan` snapshots, never from a post-write disk
  reread. A settled live project cancel adds top-level
  `project_cascades[]`; a failed settle adds `project_cascade_warning`
  and leaves the relation cancel committed. A retried apply reports the
  final successful plan. A dry run that would finish a question whose
  answer is not filed adds
  [`question_close`](questions.md#question-close). When a completing
  label leaves a waiting agent with nothing left to wait for, preview
  and write add top-level [`agent_starts[]`](#agent-starts) (omitted
  when empty) and report the starts in text, matching capture.
- **Refusals:** id-less source or target (`relate_missing_block_id`,
  because nav prompts for ids first), and every capture refusal code
  unchanged. `question_answer_required` carries `question_close` in
  `error.details`, and `relation_label_undescribed` carries `label` there
  ([RV11](#rv11-describing-a-label)).
- **Capability probe:** `bob task relate --help` exits 0.

### MD vector index

`tests/fixtures/dependent_moves/vectors.json` is the single source.
bob-plugins copies it byte-for-byte. A behavior change edits bob-cli
first.

| Section | Pins | Representative cases |
| --- | --- | --- |
| `config` | YAML → effective keys, `dependents` policies, and warning count | bare string; block and flow mappings; `free`, `move`, `Move`, `true`; unknown key; missing label; `dependents` in merge and successor; duplicate keys with conflicting policies; a mapping in two lists (overlap drop); a sequence entry |
| `rule` | small vault graphs plus a gesture → moved, stayed (with reasons), `target_verdict`, MOVED lines, and post-image Depends-On and BLOCKS lines | every MD3 fates-table row; fan-out; several sources; a `^prj` dependent; S as a `^prj`; an id-less D (minted); a closed, archived, or Event Task T; an already-closed S; `Unchanged` re-add; vault cases A–E |
| `moved_line` | parse verdicts (`accepted`, `malformed`, `not-a-line`) and formatter bytes | CRLF; tab versus space indent; slot placement next to Cancel Log, Depends-On, BLOCKS, LINKS, and an existing MOVED line |
| `copy` | every MD6 string, keyed by situation | row meta, list, zsh, capsule, strips, stay suffixes, capture rows, summary, hints, banners, notices, refusals |

## 24. Agent wait labels

Link task B as "starts after" task A and tag B with `#agent`. While A is
unfinished, B **keeps its tag**: it has no agent, bead, or workspace. When A's
work has landed, B launches by the normal path, and its agent reads the task and
the repository as they are then.

Three controls:

| To | Do this |
| --- | --- |
| Start B now | Remove the link |
| Cancel B's agent | Remove the tag |
| Say that A is good enough | Check A off |

B waits for A's *task*, never for one named agent, so redos, plans, and swarms
need nothing special. A needs no agent yet: both tasks can be linked and tagged
in one sitting.

"Landed" does not mean "reviewed". Use `Depends On` when you want to check A
before B starts.

### 24.1 The rule

An **agent wait label** is a label listed in `relations.agent_wait_labels`. Every
link with such a label on a task's own LINKS line gets one verdict about the
linked task. **The agent may start only when every verdict is `finished`.**

- Labels match by their normal key, so `Starts After:` counts.
- The generated LINKED FROM line, [mentions](#19-text-mentions), and the inverse
  `starts before` never hold anything.
- A Done or Cancelled source waits for nothing.
- The source is never Blocked. Its checkbox, lane, and `eligible` stay as they
  are, and the dispatch bridge holds the tag.
- The link must be there before the agent starts. Adding it later does not
  affect a running agent.

| State | Reason | When |
| --- | --- | --- |
| `finished` | `task_done` | A is `[x]`, live or in the `done/` archive |
| `finished` | `agent_done` | A's agent is in `review`, `review_thin`, or `accepted` with outcome `done`. Evidence is not required |
| `waiting` | `agent_active` | A's agent is `claimed`, `queued`, `held`, or `running` |
| `waiting` | `agent_requested` | A has the `#agent` tag (or a retired one) and no agent has picked it up, even if an older run is in Review |
| `waiting` | `redo_pending` | You asked for changes and the [redo](agents.md#redo) has not started |
| `waiting` | `agent_unreadable` | The agent note is missing, damaged, or in a state this `bob` does not know, as during a sync |
| `not_started` | `no_agent` | A is open and nobody works on it |
| `not_started` | `agent_dropped` | A's agent was dropped |
| `not_started` | `agent_logged` | A's last run is filed in its [Agent Log](task-anatomy.md#agent-log), and no newer agent is linked. Logging a run does not finish A, whatever the run's result was |
| `needs_you` | `agent_asks` | A's agent has a question |
| `needs_you` | `agent_failed`, `agent_partial`, `agent_declined` | The run stopped short of `done` |
| `needs_you` | `agent_unknown` | The run ended without a result that `bob` knows |
| `needs_you` | `request_refused` | A is tagged and carries a [`⚠️ AGENT:` row](agents.md#refuse) |
| `refused` | `target_canceled` | A is Cancelled and nothing replaced it |
| `refused` | `target_missing`, `target_ambiguous` | The link matches no task, or more than one |
| `refused` | `not_a_task` | The link leads to a line that is not a task |
| `refused` | `loop` | A waits for B too |

`refused` means that B can never start as it is linked.

**Which agents count.** The [agent links](agents.md) on A's own line, outside
code, whose note has an empty `next`. With several, the state is the first of
`needs_you`, `waiting`, `not_started`, `finished` that any of them has, and the
later link wins a tie. When A is tagged, only a run that is still going counts,
because the tag asks for a new one.

**Spent change requests.** `change_request` counts only in the states that
[redo](agents.md#redo) is allowed from. An accepted or dropped note keeps the key,
and there it means nothing.

### 24.2 Replacements

When a closing label closed A and moves its dependents, bob judges the task that
A links with that label, and repeats. This covers a cancel or complete label with
`dependents: move` ([§23](#23-moving-dependents)) and every
[merge label](#21-merge-labels). A `dependents: free` label is not followed.

- The label must close a task the way A is closed: a cancel or merge label on a
  Cancelled task, a complete label on a Done one. Otherwise A speaks for itself.
- With several replacements, the most urgent verdict counts: `refused`,
  `needs_you`, `not_started`, `waiting`, then `finished`.
- A chain that returns to itself or to B is a `loop`.

### 24.3 Loops

Bob follows agent wait labels and Depends On from A through unfinished tasks,
tagged or not. If B is reached, neither task could ever start, and the verdict is
`loop`. A finished task ends the search, and so does a closed prerequisite.

### 24.4 Config

```yaml
relations:
  successor_labels: [starts after]
  # Linking B to A with one of these labels keeps B's #agent from launching until
  # A's work has landed. Never blocks B itself. Empty holds nothing.
  agent_wait_labels: [starts after]
```

A label in both lists offers B to you and holds B's agent. The
[close-after list](#25-close-after-labels) skips any label already in
use here. Among the remaining lists, any other overlap removes the
label from all of them and warns once.

```text
relations: “{label}” is in agent_wait_labels and also in <lists> in <path>; it has no effect
```

**This list fails closed.** Every other list skips a wrong entry with a warning.
Here, a skipped entry would launch an agent early. So when the list is malformed,
or an entry is invalid or dropped for overlap, `bob agents requests` exits 2 with
`agent_wait_labels_invalid` and names the entry, and nothing is dispatched until
it is fixed. Other commands only warn.

An empty or missing list holds nothing: bob gives no verdicts and reads no extra
notes. **To turn the feature off, first remove the tags of the tasks that wait.**
Removing the config line launches all of them.

### 24.5 Contract

While the list is not empty, `bob agents requests` answers with
`schema_version: 4`, and every record has `waits_for[]`, one entry for each link:

```json
{
  "label": "starts after",
  "state": "needs_you",
  "reason": "agent_failed",
  "locator": "sase.md#^fix-parser",
  "title": "Fix the parser",
  "through": []
}
```

| Key | Meaning |
| --- | --- |
| `label` | The label as the config spells it |
| `state`, `reason` | The verdict, from the table above |
| `locator` | The judged task, or null when the link finds none |
| `title` | That task's title as plain text, or the link as written, such as `sase#^gone` |
| `through[]` | The locators of the replaced tasks between the link and the judged one |

With an empty list the answer stays at version 3 without `waits_for`. A reader
that knows only version 3 therefore stops instead of launching B early. Every
successful answer of either version has a top-level `agent_wait_labels[]`. Its
presence says that this `bob` knows the setting.

Bob reads the notes with their [queued changes](agents.md#queued), so a claim that
is still in the queue counts. `warnings[]` names a malformed LINKS line, which
holds nothing, and a target note that cannot be read, whose verdict is
`target_missing`.

#### New links {#new-links}

A link that is being written gets its verdict at once. `relation_successor` of
`bob capture-complete`, and each new or relabeled `relation_updates[]` row of
`bob capture` and `bob task relate`, gain `agent_wait`: an entry of `waits_for[]`
with `tagged`, which says whether B has the tag. `bob capture` judges the notes
as the whole draft leaves them.

```json
"agent_wait": {
  "tagged": true,
  "label": "starts after",
  "state": "waiting",
  "reason": "agent_active",
  "locator": "sase.md#^fix-parser",
  "title": "Fix the parser",
  "through": [],
  "message": "⧗ Starts after “Fix the parser” lands · running 12m"
}
```

- `message` is one of the [sentences](#246-words) below. `capture-complete` puts
  it in `relation_successor.message` instead.
- `bob capture` leaves it out for an untagged B when a warning already says that A
  is parked or closed.
- `locator` is null for a task that `capture-complete` finds only in the draft.
- In `capture-complete`, `verdict` stays `offers`, or is `already_closed` when A
  has landed or is closed. A label that offers nothing has no `verdict`.
- Label rows of `capture-complete` and `bob relations list` have
  `holds_agent: true`. `bob relations list` counts the configured labels in
  `agent_wait_labels`, and its header adds `· N hold`.

#### Agents that a completion starts {#agent-starts}

`bob capture` and `bob task relate` list in `agent_starts[]` every agent that
their completions leave with nothing to wait for. The key is absent when there
is none.

```json
"agent_starts": [{
  "note_path": "work.md", "block_id": "docs", "line": 4, "text": "Write the docs",
  "after": [{"note_path": "work.md", "block_id": "fix-parser", "text": "Fix the parser"}]
}]
```

An agent is listed when:

- the command turns a task Done that B waits for (directly or along a
  [replacement chain](#242-replacements)), by any of its ways to complete a task;
- every other task that B waits for is `finished`; and
- dispatch would start B now. So B is not Blocked or closed, and it has no
  `⚠️ AGENT:` row. An open [TODO](task-todos.md) holds nothing: dispatch starts B
  and tells its agent about the TODO.

`after[]` has the tasks that this command completed along B's wait paths, once
per task. The line about the last of them ends with ` · starts 1 agent`, or
` · starts 2 agents`. When that task has no line of its own, such as a subtask
that closed with its parent, a line `⧗ starts 1 agent` follows. A preview says
the same as the real run. A cancel alone reports no start.

### 24.6 Words

Every surface names the most urgent unfinished task: `refused`, `needs_you`,
`not_started`, then `waiting`, and the first link of equals.

| Situation | Chip |
| --- | --- |
| Waiting | `⧗ after “Fix the parser”` |
| Not started | `⧗ after “Fix the parser” · not started` |
| Several unfinished | `⧗ after “Fix the parser” +1` |
| Needs you | `⧗ after “Fix the parser” · needs you`, in amber |
| Refused | `⧗ after “Fix the parser” · can't start`, in amber |

A chip cuts the title at 28 characters, `…` included. The tag's tooltip has the
full title: `Will run on apollo after “Fix the parser” lands`, or
`after “Fix the parser” and 1 more land`, or on a Blocked task
`once unblocked and “Fix the parser” lands`. The `reasons` table of the vectors
has each reason in plain words, such as `Its agent failed`, and a `starts` line
(`null` when finished or refused) that says what will start the waiting agent:

| Reasons | `starts` line |
| --- | --- |
| `agent_active`, `agent_requested`, `redo_pending`, `agent_unreadable`, `agent_asks`, `request_refused` | `Starts when its agent is done, or when you check it off` |
| `no_agent`, `agent_dropped`, `agent_logged` | `Starts when you check it off, or when an agent finishes it` |
| `agent_failed`, `agent_partial`, `agent_declined`, `agent_unknown` | `Check it off to start this agent anyway` |
| `target_*`, `not_a_task`, `loop` | None — the link has to be fixed first |

While B's `sase` block says [`@auto`](agents.md#writer-pin), no machine has been
picked, so the sentence names none:

| State of B | Sentence |
| --- | --- |
| Waiting | `Bob will pick a machine after “Fix the parser” lands` |
| Blocked | `Bob will pick a machine once unblocked` |
| Blocked and waiting | `Bob will pick a machine once unblocked and “Fix the parser” lands` |
| Nothing holds it | `Bob is picking a machine` |

In the waiting chip's tooltip, the `starts` line appears after the reasons and
before `Click to open it`. With several unfinished waits, the tooltip shows one
line instead (`Starts once each is done or checked off`), or leaves it out if
any wait is `refused`. In `bob agents requests -t`, each unfinished wait prints
its `starts` line dimmed next to the reason.

A new link from B to A gets one sentence:

| Draft | Sentence |
| --- | --- |
| B is not tagged | `🪢 Offers “B” when “A” is parked or done · a tagged agent waits for “A”` |
| B is not tagged, and the label offers nothing | `⧗ “B” has no agent yet · a tagged agent waits for “A”` |
| B is tagged, A is unfinished | `⧗ Starts after “A” lands · running 12m` |
| B is tagged, A has landed | `⧗ “A” has landed · starts right away` |
| B is tagged and waits for more tasks | `⧗ Starts after “A” and 1 more land`, or `⧗ “A” has landed · still waits for “C”` |
| B is tagged and Blocked | `⧗ Starts once unblocked and “A” lands`, or `⧗ “A” has landed · starts once unblocked` |
| A can never land | `⚠ “A” was canceled · “B” would not start` |
| The link would close a loop, tagged or not | `⚠ “A” already waits for “B” · neither would start` |

After ` · ` comes what A does: `running 12m`, `queued`, `needs you`, or
`not started`. A task that is only tagged has nothing there.

An offer that leaves B out says `“B” has an agent · it starts when “A” lands`, or
`“B” already has an agent` when no such label holds it. Renaming the label with
`bob relations rename` warns that its links stop holding agents until `config.yml`
has the new name. All of these sentences are in the `copy` section of
`tests/fixtures/relation_successor/vectors.json`.

### 24.7 Known limits

- Asking for changes on A after B has started does not stop or tell B.
- Between machines, the vault sync sets the pace: B starts after the machine that
  dispatches it has A's new state.
- In a project that lands work by pull request, `done` can mean that the pull
  request is open. Use `Depends On` to wait for the merge.
- A manual agent often ends `unknown`. B then waits until you check A off.

### Vector index

`tests/fixtures/agent_waits/vectors.json` is the single source for this section.
bob-plugins copies it byte-for-byte. A behavior change edits bob-cli first. Each
vector, from `AW1` on, is one vault with its config, and says what every waiting
task reports and which words it shows.

## 25. Close-after labels

Put the label on the task that should finish later. For example, in
`reports.md` the reading task waits for *Build it* in `work.md`.

```markdown
- [ ] #task Some report ^read
  - 🪢 **LINKS:** closed after [[work#^build]]
```

Finishing *Build it* in Bob also finishes *Some report* if it can.
The notice reads `✓ Build it · also closed “Some report”`. On *Build it*,
the inverse reads `closes`. Only the authored LINKS line sets the rule.

### 25.1 Setting and timing

```yaml
relations:
  close_after_labels: [closed after]
```

A missing, null or empty list turns the rule off. Labels use the
[usual key](#rv2-key-catalog-and-display-spelling). Invalid entries warn
and are skipped. A key already used for cancellation, completion, merge,
a successor offer or an agent wait keeps its existing effect. Bob skips
it in this list with one warning. Hiding the label leaves its effect in
place. The label has no `dependents` option.

Adding the link alone never closes either task, even if the target is
already Done. A pair has one label. Changing it to a complete label
such as `implemented by` can finish the waiting task immediately under
[§18](#18-complete-labels). Renaming a label never runs the rule.

#### Before adding a link

`bob relations list` counts configured close-after labels in the header
and shows `✓ completes later` beside each one.

For a close-after label, the candidate and the `capture-parse` span carry `closes_after: true`.
When the menu includes such a candidate, `capture-complete` can return a
top-level `relation_close_after` object. Show its `message` for that row.
The `verdict` describes the target, following replacements in either link
direction.

| `verdict` | Example `message` |
| --- | --- |
| `closes_after` | ✓ Completes “Some report” when “Build it” is done |
| `replaced` | ✓ Completes “Some report” when “Build it v2” is done · it replaced “Build it” |
| `already_closed` | “Build it” is already closed · “Some report” won't close by itself |

A new or relabeled link carries the same sentence in
`relation_updates[].close_after_message`, including in a dry run. Bob omits
the sentence when it cannot identify a single effective target. Unchanged
links get no new message. These additions keep schema version 1.

### 25.2 What counts as finished

A managed finish must settle at least one of the waiting task's links
in this step. **Every** close-after link must be met. Bob follows
[replacements](#242-replacements) even through a Done task. For example,
if *Build it* was completed by *Plan it* with `dependents: move`, the report
now waits for *Plan it*. If *Plan it* is already Done, that same step
can finish the report. With `dependents: free`, *Build it* speaks for
itself. Each branch of a replacement must be Done. An agent returning
work still leaves its task open until it is finished.

A finish marks the waiting task `[x]` with `[completion::]` and the same
`[closed_at::]` minute. A task without a block ID is found and edited by
line. It gets no new ID. The finish counts in the same step for other
waiting tasks. Chains can therefore finish together. Each task finishes
at most once, and a loop cannot start itself. Normal dependent recovery
applies. A newly finished task is never offered as next.

### 25.3 What stays open

A task with another unmet link waits quietly. A missing, ambiguous or
unreadable target, an unknown status or a replacement loop cannot prove
a link met. When Bob holds a task, it leaves the row unchanged and says why.

| Code | Why the task stays open |
| --- | --- |
| `blocked` | An open prerequisite remains or Bob cannot verify it is closed. |
| `open_requirement` | A requirement is pending. |
| `open_subtask` | A nested task is open. |
| `planned_today` | A live link to it remains in an unfinished Pomodoro in today's plan after the step. |
| `repeats` | It needs its next occurrence. |
| `question` | It needs the question close and filing checks. |
| `email` | It links a saved mail thread. |
| `event` | It is a calendar event. |
| `project` | It is the project task. |
| `agent` | An agent is requested, active, waiting for review or cannot be checked. |
| `canceled` | The target was canceled without a replacement. |

In Progress and a later scheduled date alone do not hold a task.
A completed email, event or project task can still satisfy a link.
Canceling *Build it* without a replacement says
`“Some report” was waiting for this · still open`. Notices name up to two
waiting tasks and count any more. An ordinary close adds no notice.

### 25.4 Limits

The rule runs on managed closes. Checking a box directly, ticking it on
the phone, calendar settling, scheduled jobs and `bob task reconcile` do
not run it. Reopening the report leaves it open. A report still in the
write queue when its target closes arrives open and stays open. To repair
a missed close explicitly, use `bob task close-after TASK`. Finishing a
reading task this way marks its reference read just as a manual finish does.

The shared examples in `tests/fixtures/close_after/vectors.json` cover the
setting, the exact edits, held and waiting tasks, and the words shown
before and after a close. The plugins use a byte-for-byte copy.

### 25.5 Preview or repair a missed close {#close-after-command}

Pass the task you finished. To see what would happen before you finish it,
use the first command. The second applies the rule after the finish.

```bash
bob task close-after -d work:build
bob task close-after work:build
```

Use one or more `note:block-id` or `[[note#^block-id]]` locators. A live run
refuses the whole request with `task_not_done` if any supplied task is open.
A dry run treats open tasks as Done for planning only. Neither mode changes
the supplied tasks. A second run with nothing left to close writes nothing.
When repairing several finishes together Bob uses the latest recorded close
minute, falling back to the current minute if none was recorded.

Like [`bob task relate`](#md9-bob-task-relate), a live run locks the vault,
syncs before and after, checks its inputs before writing and commits the
changed files together. Use `-o` to skip both syncs and commit locally.
`-r SECONDS` sets the lock and retry budget (60 by default, 0 to fail fast).

With `-f json`, schema version 1 reports the following lists.

| Field | Contents |
| --- | --- |
| `tasks` | The supplied tasks, once each, in input order. |
| `closed` | Each waiting task Bob finishes, with its exact `before` and `after` lines, excluding the line ending. |
| `held` | Tasks Bob leaves open, each with a [reason](#253-what-stays-open) and a readable `message`. |
| `waiting` | Tasks with a link still unmet. They stay out of the notice. |

Each row gives a vault-relative `path`, one-based `line`, `block_id` (null
if unnamed) and `title`. The top-level `message` is the notice or an empty
string. A dry run with any finishes also supplies `accept_message` for the
Agent Card, such as `Accepting also closes “Some report”`. It names only
tasks in `closed`.

`planned_paths` and `write_images` describe writes with before and after
SHA-256 hashes. Check `ok`, `applied`, `deferred`, `recovery`, `warnings`,
`commit` and `error`. A preview has no applied paths or commit.
