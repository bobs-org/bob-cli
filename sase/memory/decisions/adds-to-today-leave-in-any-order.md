---
keyword: Adds To Today Leave In Any Order
aliases:
  - split order for today
  - captures that only add to today
  - capture-split order rule
summary:
  bob capture-split lets a capture that only adds its own task, link, or note to
  today's note leave before another one that only adds; it refuses when either
  may change a session, a link, or a linked task, or when a later item can tell
  the order.
metadata:
  scope: project
  status: accepted
  decided: 2026-12-31
---

**Applies to.** `bob capture-split` in bob-cli. Bob Mac Capture shows the answer
unchanged.

**Claim.** Every item of a draft has one of three effects on today's note:

1. **Apart** never reaches it.
2. **Adds** puts its own task, link, or note there with ordinary placement: new
   `@r:id` tasks, tasks tagged `#agent`, `%n` notes, new project notes, and `%z`
   snoozes of a new task. An unfinished item with words of its own counts here,
   because it cannot be captured yet and has no turn to lose.
3. **Changes** may operate on a session, move or remove a link, retype a task on
   landing, or is too uncertain to classify. This covers every session operator,
   any link, toggle, completion, move, or block of an existing task, a named
   destination (`#name`), a note that also retypes its task or gives it a
   prerequisite, errors, and unfinished items without words of their own.

The split refuses with `split_order` when an item above and the chosen item both
reach today and at least one of them changes it. Two adds trade places, unless an
item below can pick an entry or a link by number, position, or name, as `x!1`,
`=~2`, and a bare `=` do. The other refusals of
[[decisions:one-item-leaves-through-bobs-split]] stand: linked items, `x=` runs,
note pulls, shared task edits, and the proof that both drafts keep their meaning.

**Why.** Two new tasks that each put their own link in today's note do not
conflict, yet the old yes-or-no fact "may touch Pomodoros" refused them. It also
let an unfinished neighbour such as `Fix the bike @+` block the send, which the
one-item gesture promises never happens. Pairs of 19 kinds of capture, sent in
both orders on three ledgers, wrote the same notes apart from link order when both
only added. A link to an existing task is not an add: it can drop prerequisites or
remove a session that it empties, and the parse cannot tell when
([[decisions:capture-link-drops-blocking-deps]]). A later `x!1` means whichever
link is first by then ([[decisions:close-selections-list-explicitly]]).

Rejected alternatives:

- **Plan both orders in memory and compare.** It is exact, but it runs the whole
  capture planner twice on every Ctrl-G, cannot read an unfinished neighbour, and
  its answer would depend on the ledger at that moment.
- **Let a second Return override the refusal.** It needs a new panel state and
  still interrupts the ordinary case.

**Cost.** The order of links and of new placeholder Pomodoros can differ from the
draft. Implicit destinations and automatic session names resolve when an item is
sent: a `%n` note or an untyped task can land under another Pomodoro than it would
have in draft order ([[decisions:open-pomodoro-names-follow-task-links]]). Some
harmless pairs still refuse, such as a new task and a toggle.

**Reopens when.** Reordering two adds changes a task or a session operation, or
Bryan often meets a refusal between captures that do not conflict.

Supersedes in part [[decisions:one-item-leaves-through-bobs-split]]: only the
clause that any reordering of today's Pomodoros refuses.

Evidence: `plan:202612/split_adds_to_today.md` (approved; reviewer decision
`record_add_rule = yes`); task bead `bob-cli-1bp`;
`src/native/capture_split/reach.rs`; `src/native/capture_split/tests.rs`;
`tests/cli/capture/split.rs`; `docs/capture.md#capture-split-order`.
