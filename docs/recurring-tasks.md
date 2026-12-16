---
title: Recurring tasks
description: The recurrence rules Bob understands, Bob's shorthand, and what refuses by name.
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
out; closing early pulls it in). Fixed-cadence rules step once from the
reference, even when that date is still past: a missed run stays visible
rather than silently fast-forwarding.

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

- `unsupported recurrence rule: '<rule>'` — the text is outside the grammar
  above. This includes rules Tasks would silently reinterpret: Bob refuses
  `every week on Funday` instead of ignoring the weekday, refuses
  `every 3 days on Monday` instead of dropping its tail, and refuses `every
  2 weekdays` instead of guessing what the interval counts.
- `recurring task has no due, scheduled, or start date for rule '<rule>'` —
  the rule parsed but there is no date to count from.

A refused close writes nothing. Later phases teach the lints that flag these
rows before close time and the Task Card stage that repairs them.
