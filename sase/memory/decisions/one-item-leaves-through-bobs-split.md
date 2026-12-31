---
keyword: One Item Leaves Through Bob's Split
aliases:
  - ctrl-g return
  - capture one item
  - capture-split
  - one-item capture
summary:
  bob alone splits a bulk draft at the caret and proves both standalone drafts
  preserve meaning; Mac Capture submits the isolated item through its normal
  single-item path and restores the rest on confirmed success, refusing linked
  or order-dependent splits.
metadata:
  scope: project
  status: superseded-in-part
  decided: 2026-12-30
  superseded_by: decisions:adds-to-today-leave-in-any-order
---

**Applies to.** `bob capture-split`, `bob-cli`, and Bob Mac Capture.

**Claim.**

1. **Bob alone splits and proves both parts.** `bob capture-split -c BYTE`
   (read-only, schema 1, zero-based UTF-8 byte offsets) locates the capture
   at the caret, attaches any shared `@@route` declaration, `@file` /
   `@file#section` list header, or `%t` template needed by either side, and
   preserves every untouched byte (including CRLF and Unicode). Before
   answering, bob re-parses both standalone drafts (wire and strict) and
   proves every surviving item keeps its original meaning and bindings.
2. **Unsafe splits refuse.** Bob exits 1 with a short, display-ready message
   when the cursor is on a shared header or empty draft (`split_no_item`),
   when draft-local references (`&-`, `&^id`, `*`, `~`, `~~`, or targets
   created in the draft) link this item to another (`split_linked`), when
   sending the item first could reorder today's Pomodoros, an `x=` run, a
   task edit before a use, or a note pull across a filing (`split_order`),
   or when either draft changes meaning or overlaps another item
   (`split_not_exact`).
3. **The panel submits the item through its normal path.** On Ctrl-G Return
   (or **Edit → Capture This Item**), Bob Mac Capture holds the original
   draft, swaps in `item.text`, and runs ordinary parse, preview, guards,
   and interactive cards on that standalone single-item draft. Unrelated
   unfinished neighbours stay out of the way, and every existing prompt,
   unseen override warning, Pull-In card, Took card, or error runs
   unchanged. Only confirmed capture success removes the sent item,
   installs `rest.text` at `rest.cursor`, clears native undo so Undo/Redo
   cannot resurrect the sent item, and keeps the panel open.
4. **Recovery is lossless.** Cancelling, hiding, stashing, or quitting while
   an item is isolated restores or stashes every unsent byte together.
   Unchanged or emptied edits rejoin directly; edited items with an intact
   shared prefix splice back into the source range only after a second
   `bob capture-split` proves both drafts byte-for-byte. Changed prefixes
   or unproved edits stay isolated until fixed, explicitly reverted, or
   stashed as a recoverable pair.

**Why.** Finding an item's boundaries, carrying shared `@@route`, list, or
`%t` headers, and proving that neither half changes meaning are capture
grammar. Keeping them in `bob` preserves the single-grammar rule of
[[decisions:mac-capture-is-a-thin-client]]. Running the isolated item
through the existing single-item submit path guarantees every guard and
interactive card applies without duplicate UI logic.

Rejected alternatives:

- **Capture a filtered item from the full draft (`bob capture --item N`).**
  The submit path checks the whole draft at each step, so an unrelated
  unfinished neighbour would still block the item and every check would
  need its own exception. An older `bob` would also file the unknown flag
  as task text.
- **A separate quick-submit path that skips the editor.** It would have to
  re-implement every rule for when Bob needs an answer, and any new card
  added later could be skipped silently.

**Cost.** Ctrl-G adds one read-only `bob capture-split` subprocess on its
own `split` lane — never per keystroke
([[decisions:capture-keystrokes-have-latency-budgets]]). Release builds on
Apollo measured 18.6–50.1 ms p50 across 3-item to 20-item drafts without
regressing keystroke lanes beyond the 20% gate
(`docs/develop/capture-performance.md#capture-split-cost`). Rejoining an
edited isolated item requires a second `capture-split`, and unproved or
prefix-changing edits stay isolated until reverted or stashed as a pair.
Splitting proves parse-time meaning rather than final vault layout: items
sent one by one can land in another order inside a note, and a later item
finishing a task can leave an extra backlink/ID that a single whole-draft
capture would omit. Linked ([[decisions:same-capture-dependencies]]) and
order-dependent items refuse and must be captured together.

**Reopens when.** Safe drafts are frequently refused (for example, wanting
to rewrite `&^id` in remaining items into vault links after capturing the
target), Bryan wants to send several chosen items at once or combine Ctrl-G
with Control-Return or copy, or split latency on the Mac breaks the
spotlight interaction.

Supersedes in part [[decisions:mac-capture-is-a-thin-client]]: only the
rule that every draft is submitted as one aggregate `bob capture` call and
the panel hides after success. The rest of that record — `bob` as the sole
grammar, completion, preview, and write authority — stands.

Links [[decisions:q-and-ctrl-bracket-mirror-esc]],
[[decisions:similar-tasks-are-a-settled-heads-up]], [[glossary:capture]],
[[glossary:bulk-capture]], and [[glossary:capture-panel]].

Evidence: `plan:202612/capture_one_item.md` (approved 2026-12-30; reviewer
decisions `record_decision = yes`, `mark_thin_client = yes`,
`fix_glossary_terms = yes`); task bead `bob-cli-1ar`, epic `bob-cli-1ar.1`;
bob-cli `18778a709` (`bob capture-split`, `docs/capture.md#bob-capture-split`,
`docs/develop/capture-performance.md#capture-split-cost`); bob-mac-capture
`b4a19f1f` (split client and held draft), `0da1bdfd` (Ctrl-G Return submit
and recovery), `aff4a3d8` (spotlight, steady hand-off, waiting row, and
Edit menu; `docs/reference/mac-capture/protocol.md#splitting-a-draft`,
`docs/reference/mac-capture/capture-panel.md#capture-one-item-from-a-bulk-draft`).

Superseded in part by [[decisions:adds-to-today-leave-in-any-order]]: only the
clause that any reordering of today's Pomodoros refuses. Captures that only add to
today's note may leave in any order.
