---
title: Recurring tasks
description: Recurrence rules, occurrence planning, recipe movement, and chain links.
---

# Recurring tasks

Bob owns the recurring spawn: every managed close of a recurring task goes
through one planner that writes the next occurrence with Tasks' dates and
Tasks syntax on disk. The engine behind it is pure (`src/native/task_recur/`)
and pinned to Tasks 8.7.0 by golden vectors
(`tests/fixtures/task_recur/rule_vectors.json`), whose expected dates were
computed by Tasks' own `Recurrence` — never hand-authored.

## Rules Bob understands

Every rule starts with `every` and may end with `when done`
(case-insensitive). Dates are date-only.

| Shape | Examples |
| --- | --- |
| `every [N] day(s)` | `every day`, `every 28 days` |
| `every weekday` | Monday to Friday |
| `every [N] week(s) [on <Day>[, <Day>...]]` | `every week`, `every week on Monday`, `every week on Tuesday, Friday`, `every 2 weeks on Monday` |
| `every [N] month(s) [on [the] <spec>...]` | `every month`, `every month on the 1st`, `every month on the last`, `every month on the last Friday`, `every 3 months on the 1st Monday` |
| `every [N] year(s)` | `every year`, `every 2 years` |
| `every <Month> [and <Month>...] on [the] <spec>...` | `every January on the 2nd Monday`, `every April and December on the 1st and 24th` |
| `every [N] year(s) on <Month>... [<spec>...]` | `every 2 years on January 15` |

A `<spec>` is an ordinal day (`1st`), `last`, a weekday (`Tuesday`), or an
ordinal weekday (`2nd Wednesday`, `last Friday`, `2nd last Friday`), joined
with `and` or commas.

Date math follows Tasks: the reference date is the due date, then scheduled,
then start. Other present dates keep their day offset from the reference —
a task due two days after its scheduled date keeps that gap. `when done`
counts from the gesture day instead (closing late pushes the next occurrence
out; closing early pulls it in). Fixed-cadence rules step from the reference
date, even when that date is still past. The close planner advances one more
run when the resulting reference is still on or before the gesture day; any
remaining overdue run is reported with `still_due`.

Month-end clamps instead of skipping: `every month` from January 31 lands on
February 28. A rule that names its day skips months without one: `every
month on the 31st` jumps from January 31 to March 31. Leap days clamp the
same way (`every year` from February 29, 2024 lands on February 28, 2025).

## Shorthand

Short forms expand to canonical Tasks English. A trailing `!` adds
`when done`. Full Tasks English passes through unchanged.

| Shorthand | Rule |
| --- | --- |
| `1d`, `28d` | `every day`, `every 28 days` |
| `1w`, `2w` | `every week`, `every 2 weeks` |
| `1m`, `3m` | `every month`, `every 3 months` |
| `1y`, `2y` | `every year`, `every 2 years` |
| `mon,fri` | `every week on Monday, Friday` |
| `weekdays` | `every weekday` |
| `1st`, `15th` | `every month on the 1st`, `every month on the 15th` |
| `last` | `every month on the last` |
| `28d!` | `every 28 days when done` |

## Refusals

A close on a recurring row never guesses. Two refusals name the rule:

- `unsupported recurrence rule: '<rule>'` (`recurring_rule_unsupported`) — the
  text is outside the grammar above. This includes rules Tasks would silently
  reinterpret: Bob refuses `every week on Funday` instead of ignoring the
  weekday, refuses `every 3 days on Monday` instead of dropping its tail, and
  refuses `every 2 weekdays` instead of guessing what the interval counts.
- `recurring task has no due, scheduled, or start date for rule '<rule>'`
  (`recurring_undated`) — the rule parsed but there is no date to count from.

A refused close writes nothing. `bob freshness list` flags the same rows
before close time:

| Code | When | Repair |
| --- | --- | --- |
| `recurring_invalid_rule` | An open row's `[repeat::]` is outside the grammar. The message quotes the rule. | Edit the field, or press `r` on the Task Card to rewrite the rule with a live next-three preview. |
| `recurring_stale_fields` | An open recurring row still carries `[fresh::]`, `[keeps::]`, `[unblocked::]`, or `[created_at::]`. | `bob task tidy` strips those fields. |
| `recurring_recipe_stranded` | An open clone sits adjacent to a closed occurrence that still has the recipe (reqs or named drawers) while the open row has none. Report only; names both lines. | Leave the pair; the next epic's raw-click backstop repairs it. |
| `recurring_undated` | An open recurring row has no scheduled, due, or start date. | Add a date. |

## Done planning

For a managed Done, Bob closes the current occurrence and plans its next
occurrence in the same postimage. The next task is placed immediately above
the closed task. Its checkbox is `[?]` when its earliest date is in the
future and `[ ]` otherwise. Fixed cadence advances from the current reference
date; `when done` advances from the gesture day. If a fixed cadence still
lands on or before the gesture day, Bob advances one additional run and marks
`still_due` in the close summary.

The spawn keeps the description, tags, repeat rule, type, priority, refresh
setting, and other ordinary fields. It gets `[created:: today]` and the next
start, scheduled, and due dates with their original offsets. Bob strips
per-occurrence fields (`fresh`, `keeps`, `unblocked`, `created_at`,
`closed_at`, `completion`, `cancelled`, `id`, `dependsOn`, and snooze fields),
the old block ID, `#prj_is_blocked`, and `#awaiting_reply`. The closed task
keeps its IDs and dependency fields.

Recipe rows move to the spawn in task-block zone order:

| Row | Result |
| --- | --- |
| A depth-one requirement subtree where every requirement is open and none is `#once` | Moves intact, including attached notes. |
| A requirement subtree with a dropped, carried, completed, or `#once` row | Stays as the record; a reset copy moves with requirements reopened, `#once` branches omitted, and req IDs and `created_at` removed. |
| A depth-one `#once` requirement | Stays and is not copied. |
| A named drawer other than Notes | Moves intact. Put standing instructions in a named drawer. |
| Notes drawer and loose notes | Stay with the closed occurrence. |
| Open nested task | Moves with its task block. |
| Closed nested task, Gmail wire, managed links, or logs | Stays with the closed occurrence. |

### Occurrence chain

`recur.auto_link` controls whether Bob adds the inert `recurred from`
relation. Its values are `smart` (default), `all`, `non_checklist`, and
`off`. `smart` links every non-checklist task, plus a PRE/POST checklist
when the closed occurrence has a staying record row or an authored `^id`.
The new task receives `🪢 **LINKS:** recurred from [[#^<old-id>]]`; the
closed task receives the canonical `🪢 **LINKED FROM:**` mirror. When a
link is created, Bob keeps an authored ID or mints an occurrence-dated ID
for each side, checking the current note and paired `done/` archive for
collisions. Existing IDs with the minted date shape for that occurrence
remain stable.

The relation is history only. It never becomes a dependency or task link.
`bob task reconcile` keeps both lines byte-stable, and archive link repair
keeps the pair resolvable after either task moves to `done/`.

## Skip and Stop

Skip is a managed cancel that still writes the next occurrence. The closed
row is `[-]` with `[cancelled::]` and `[closed_at::]`, a Cancel Log records
the skip, and the spawn is the same recipe move as Done. The default log
reason is `skipped this occurrence`; a caller may pass a different reason.

Stop ends the series. The closed row is `[-]` with `[cancelled::]` and
`[closed_at::]`, a Cancel Log records `🛑 series ended` (plus ` · {reason}`
when the caller passes one), and Bob writes no spawn and no chain. Recipe
rows stay on the cancelled task.

Neither kind calls the ordinary close-field helper after the planner has
already written `[closed_at::]`; a second pass would strip the minute.

## Reopen reversal

Reopening a managed recurring close asks `plan_reopen_reversal`. It finds
the spawn by the `recurred from` / `recurred to` pair, or — when the close
did not mint a chain — by a strict unlinked pair: the previous same-indent
open recurring task, blanks only between the two blocks, the same
description, the same normalized rule, and the spawn's `[created::]` date
equal to the closed row's close date.

When that spawn is still a byte-for-byte replan of the reconstructed
pre-close (always replanned as Done from the original close clock, with
this close's Cancel Log entry ignored so a Skip does not look like a
surviving record), the reversal removes the spawn, returns its recipe to
the reopened row, keeps the Skip Cancel Log as history, and appends a
Reopen Log (`*stamp* — reopened`) in one write. Reset copies
that lived only on the spawn are dropped; the closed row keeps its original
requirement stubs. An edited spawn is left alone. Stop has no spawn, so
reversal finds none.

`tests/fixtures/task_recur/spawn_vectors.json` pins Done, Skip, and Stop.
`tests/fixtures/task_recur/lifecycle_vectors.json` pins the reversal.
bob-plugins copies both files.

## Surfaces

Every managed close of a recurring task goes through the planner:

- `!` (`bob capture -d` whole-item completion) routes a recurring root
  through `plan_recurring_close(Done)` inside the staged batch, then runs
  successors, retirement, offer-close, and settle exactly once. The JSON
  gains an additive `recurrence` object with the spawn line, next dates,
  chain target, minted IDs, and moved counts. Unparseable and undated
  rules refuse with `recurring_rule_unsupported` / `recurring_undated`,
  naming the rule.
- The `!` picker lists recurring rows as enabled; the `recurring` flag
  stays for display. There is no sink-last sort and no disabled reason.
- Pomodoro `x` / `=x` routes a recurring linked root through the planner.
  A recurring descendant reached by a tree close stays open with reason
  `recurring` under both root policies — a chore embedded under other
  work never closes implicitly.
- Relation complete labels on a recurring target close through the
  planner (Done). Relation cancel labels keep refusing, naming Skip or
  Stop on the Task Card, because a label cannot say which one. Relation
  merge labels keep refusing a recurring source.
- Merging into a recurring task refuses with `merge_target_recurring`:
  merge into its Notes drawer instead, so the source does not recur
  forever. Drawer and section targets on a recurring task stay allowed.
- No message says Tasks writes the next occurrence. Closes that Bob now
  owns name Bob's spawn; refusals that stay refused name `!` or the Task
  Card Skip/Stop gesture.
- Mac Capture inherits all of this through bob's JSON with no Swift
  change and no protocol capability change.

## Pilot checklist

Live with three shapes for a week before trusting the chain: a bare daily
checklist row, a chip-heavy review with reqs and a named drawer, and an
overdue fixed-date chore. Close each through its usual surface (`!`, `x!`,
or Ctrl+Enter) and check four things after every close:

- the next occurrence exists with Tasks' dates and the recipe aboard;
- the closed row keeps the record and no history link points at the wrong
  occurrence;
- no duplicate head: one spawn per close, never two;
- no retyped instructions: standing text lives in a named drawer, not the title.

`bob freshness list` stays free of `recurring_*` rows through the week. A
raw checkbox click outside the managed surfaces leaves the recipe behind;
`recurring_recipe_stranded` names the pair until the backstop repairs it,
so close through a managed surface next time.
