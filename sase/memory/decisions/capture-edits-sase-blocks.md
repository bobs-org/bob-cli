---
keyword: Capture Edits A Task's SASE Block Through An Explicit Plus Target
aliases:
  - sase block capture
  - existing-task sase edit
  - plus-target sase block
summary: >-
  A marker-only `@route+id` item may set, replace, or clear the task's SASE
  block, optionally arming `#agent` with `%o:agent`; grammar 52.
metadata:
  status: superseded-in-part
  decided: 2026-12-20
  superseded_by:
    - decisions:machine-owns-agent-request
    - decisions:capture-notes-carry-task-edits
    - decisions:agent-tasks-land-in-today
---

**Applies to.** bob-cli Capture parsing, completion, preview, and commit; Bob Mac Capture remains a thin client.

**Claim.** A resolved, open, marker-only `@route+id` item may set or replace the target's Zone 3 SASE block with a trailing `%sase: <text>` or a standalone child `sase` fence, or clear it with `%sase!`. It may optionally add `%o:agent` before `%sase:`, or on the header with a child fence, to arm `#agent` in the same atomic write. Nothing else may share the item. The edit skips Ensure Next and preserves lane, status, dates, links, and the daily ledger. `%sase!` leaves any request tag in place. One tail or one fence per item is allowed, and combining them refuses. An empty tail previews the current recipe but refuses on submit. The payload is raw: Bob skips at most one separating space and never interprets marker-looking text in the payload.

New tasks may carry the same `%sase:` tail or child fence as a draft recipe.

Grammar 52 (`GRAMMAR_REVISION = 52`, `feat(capture)!`). `bob capture-parse` emits `sase_block_payload` spans (zero-based half-open UTF-8 byte offsets over payload bytes only) with `sase_payload_source`. `bob capture --dry-run` reports `existing_sase_block` (`absent`/`present`/`invalid`) and `inferred_route`. Existing edits report exact before/after `task_blocks` diff rows. `schema_version` stays 1. Bob owns the recipe envelope; the payload stays opaque, so clients render the spans Bob returns ([[decisions:mac-capture-is-a-thin-client]]).

Tag-only `%o:<tag>` behavior, `tag_conflict` group checks (with Task Card Tags as the swap gesture), refusal of every other operation on the item, and bare `@route+id` Ensure Next all remain exactly as [[decisions:capture-tags-existing-tasks]] states.

**Why.** Capture is keyboard-first, and a one-line recipe (`@foo+bar %sase: %m:@xlarge #plan`) has to land without a mouse-only modal or a second grammar inside bob-cli. The explicit plus marker already distinguishes a guarded existing-task edit from Ensure Next. Carving the raw payload before `%s` directive matching and draft splitting keeps marker-looking text inside the recipe inert. Optional `%o:agent` before the recipe arms dispatch in the same write without inventing per-option tags.

Rejected alternatives:

- **Treat bare `@route+id` as a recipe edit.** It already means Ensure Next and moves the task link; the new action must not change status or the ledger.
- **Per-option tags such as `#agent_plan`.** Combinatorial growth [[decisions:capture-percent-o-tags-tasks]] already rejected, and `bob agents bind` strips them on claim.
- **Recipe editing only through Obsidian or a mouse-only modal.** Capture is keyboard-first; 1-line edits have to stay in the single input.
- **Let `bob-cli` parse SASE grammar.** It would couple Bob to SASE and break [[decisions:mac-capture-is-a-thin-client]].

**Cost.** Grammar 52 (`feat(capture)!`) is a breaking client gate. Raw-payload carving runs ahead of the `%s` directive matcher and draft splitting. Completion and rewrite stay inert inside recipe spans. Existing-task preload still happens at preview/commit, not per menu keystroke.

**Reopens when.** Recipe edits are needed on colon-linked or closed tasks, a client needs Bob to interpret SASE payload, or measured preview latency breaks [[decisions:capture-keystrokes-have-latency-budgets]].

**Evidence.** `plan:202612/bob_cli_sase_blocks.md`; `research:202612/sase_macro_code_blocks/sase_macro_code_blocks__final.md`; `docs/capture.md`; `docs/reference/{capture-syntax,json-capture,json-outputs,compatibility}.md`; `tests/fixtures/capture_sase/parse.json`; `tests/cli/capture/sase_blocks.rs`; `tests/cli/agents_claim.rs`; `tests/cli/agents_refuse.rs`; bob-cli `b977061d` (isolate raw tails and child fences), `ca799e10` (Zone 3 edits and dry-run metadata), `2ad24260` (grammar 52), `59eb46b5`, `e6a05c9a`, `b034b4af`, `ad825fff` (payload isolation, dispatch-contract, claim, and clear).

Supersedes in part [[decisions:capture-tags-existing-tasks]]: a marker-only `@route+id` item may also set, replace, or clear the task's SASE block, optionally arming `#agent` with `%o:agent`; every other operation still cannot share the item.

Superseded in part by [[decisions:machine-owns-agent-request]]: with `agents.machines` configured, a name glued to the marker (`%sase:apollo`) sets the block's owning machine, so an edit may change the recipe, the machine, or both and keeps the part it does not name. `%sase!` clears both, and refuses while an armed task names a machine other than the default. The capture grammar is 54. The target rules, raw payload handling, and every other clause stay.

Superseded in part by [[decisions:capture-notes-carry-task-edits]]: notes for the same task may share the item with a recipe edit.

Superseded in part by [[decisions:agent-tasks-land-in-today]], for a newly added `#agent` only: `%o:agent` beside a recipe edit, when it newly adds `#agent`, also links the task into today's note and raises Ready to Next, and it refuses while the task sits in an inbox. A recipe edit without it still preserves the lane and the daily ledger.
