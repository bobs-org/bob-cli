---
title: Recurring tasks
description: Recurrence rules, occurrence planning, recipe movement, and chain links.
---

# Recurring tasks

Each repetition is a separate task called an **occurrence**. **Done**
completes the current occurrence and **Skip** cancels it. Both keep the
closed task and create the next one. **Stop** cancels the current
occurrence and ends the series.

The repeat rule and dates use Obsidian Tasks syntax. The date examples
in `tests/fixtures/task_recur/rule_vectors.json` use expected values
computed by Tasks 8.7.0.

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

The **reference date** is the due date if present, otherwise the scheduled
date, otherwise the start date. Other dates keep their offsets. For example,
a task scheduled two days before it is due keeps that gap.

- `when done` counts from the day the occurrence closes.
- A fixed schedule counts from the reference date. If the first step lands
  on or before the close date, Bob sets `still_due: true` and advances
  exactly once more. The flag records that extra step.

For example, closing a daily task on October 20 advances an October 19
due date to October 21. An October 16 due date advances only to October 18.
Both results have `still_due: true`.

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

Done and Skip require a supported rule and a valid due, scheduled, or start
date, even with `when done`. Stop can end a series with a missing date or
an unreadable rule. A whole-item `!` close exits 2 on either error.

- `unsupported recurrence rule: '<rule>'` (`recurring_rule_unsupported`) — the
  text is outside the grammar above. This includes rules Tasks would silently
  reinterpret: Bob refuses `every week on Funday` instead of ignoring the
  weekday, refuses `every 3 days on Monday` instead of dropping its tail, and
  refuses `every 2 weekdays` instead of guessing what the interval counts.
- `recurring task has no due, scheduled, or start date for rule '<rule>'`
  (`recurring_undated`) — the rule parsed but there is no date to count from.

A refused close writes nothing. `bob freshness list` can flag these issues.

| Code | When | Repair |
| --- | --- | --- |
| `recurring_invalid_rule` | An open row's `[repeat::]` is outside the grammar. The message quotes the rule. | Edit the field, or press `r` on the Task Card to rewrite the rule with a live next-three preview. |
| `recurring_stale_fields` | An open recurring row still carries `[fresh::]`, `[keeps::]`, `[unblocked::]`, or `[created_at::]`. | `bob task tidy` strips those fields. |
| `recurring_recipe_stranded` | Only the closed task has requirements or drawers other than Notes. The two task lines are adjacent at the same indentation, with matching descriptions and rules. The open task was created on the close date. | The report names both lines. Check which instructions belong on the open task. |
| `recurring_undated` | An open recurring task outside the PRE/POST checklists has no scheduled, due, or start date. | Add a date. |

## Done planning

Bob inserts the next task (the **spawn**) above the closed one in the
same edit. [Status grouping](capture.md#settle-every-changed-note-leaves-grouped)
can separate them. The spawn starts Blocked `[?]` when its earliest date
is in the future and Ready `[ ]` otherwise. The standing instructions
that travel with it form its **recipe**.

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
| A depth-one requirement subtree where every requirement is open and none is `#once` | Moves intact, including attached notes and every `^id`. |
| A requirement subtree with a dropped, carried, completed, or `#once` row | Stays as the record; a reset copy moves with requirements reopened, `#once` branches omitted, and `created_at` and every row's `^id` removed, notes included. The IDs stay on the record, so links to them still open it. |
| A depth-one `#once` requirement | Stays and is not copied. |
| A named drawer other than Notes | Moves intact. Put standing instructions in a named drawer. |
| Notes drawer and loose notes | Stay with the closed occurrence. |
| Open nested task | Moves with its task block. |
| Closed nested task, Gmail wire, managed links, logs, one of [Bob's warnings](task-anatomy.md#warnings), or an [answer](task-anatomy.md#answer) | Stays with the closed occurrence. |

### Occurrence chain

`recur.auto_link` controls whether Bob adds the inert `recurred from`
relation. Its values are `smart` (default), `all`, `non_checklist`, and
`off`. `smart` links every non-checklist task. A PRE/POST checklist task
(`#gtd` with `#pre` or `#post`) gets a link only if it has an authored
`^id` or an existing child row that stays with the closed occurrence.
The new task receives `🪢 **LINKS:** recurred from [[#^<old-id>]]`; the
closed task receives the canonical `🪢 **LINKED FROM:**` mirror. When a
link is created, Bob keeps an authored ID or mints an occurrence-dated ID
for each side, checking the current note and paired `done/` archive for
collisions in any case. Existing IDs with the minted date shape for that occurrence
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

| Action | Effect on a recurring task |
| --- | --- |
| [`bob capture '!work:water'`](capture.md#completing-tasks-with) | Done. `-d` previews the close and `-f json` reports [the next occurrence](reference/json-capture.md#recurring-closes). The `!` picker ranks recurring tasks normally. |
| [`-T` / `--took`](capture.md#recording-a-past-pomodoro-with-took) | Refused even for `-T 0`. Use `!` alone to complete the occurrence. |
| Pomodoro close with a Done outcome, such as `x!` | Done for a directly linked task. A recurring descendant reached through another task stays open with reason `recurring`. |
| [Complete label](task-relations.md#18-complete-labels) in capture | Done for the source of the relation. |
| Cancel label | Refused. The [Task Card](projects.md#task-card) offers Skip or Stop with `Space x` on a single recurring task. |
| [Merge](task-merge.md) | A recurring task cannot be the source or the destination task. A drawer or section remains a valid destination. |
| [`bob agents accept`](agents.md#accept) | Refused with `invalid_value`. |

## Pilot checklist

Each Done or Skip creates exactly one next occurrence. With the default
`smart` linking policy, these cases illustrate what remains on each task.

| Original task | Expected result |
| --- | --- |
| Daily PRE checklist item without an ID or record | A new occurrence without a history link |
| Review with open requirements, a named drawer, and a Work Log | Requirements and drawer on the new occurrence, Work Log on the closed one |
| Overdue fixed-date chore outside a checklist | One or two date advances, with a history link to the closed occurrence |

A raw checkbox click outside these actions can leave the recipe behind.
`bob freshness list` warns when the pair matches the
[`recurring_recipe_stranded` criteria](#refusals).

## Related

- [Capture syntax](reference/capture-syntax.md#bang-complete)
- [Recurring task configuration](reference/configuration.md#recur)
- [Freshness review](freshness.md)
