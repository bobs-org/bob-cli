---
title: "Freshness and the review walk"
description: "How confirmation dates drive NEW, TICKLER, and ROTTEN review without changing lanes."
search:
  boost: 2
tags:
  - CLI
  - Obsidian
---

# Freshness and the review walk

This concept explains how a human confirmation date drives review without ever moving a task between lanes.

Freshness is the local calendar date a human last confirmed that an open task still needs doing as written, stored as `[fresh:: YYYY-MM-DD]`. It is not creation time, completion, priority, or activity. Absence means NEW: nobody has confirmed the task yet. A visible, non-recurring Ready task becomes due when it is new, when its schedule returns it as a tickler, when an automatic unblock resurfaces it, or when its confirmation grows stale enough to be rotten. Classification never edits the task status; review only decides what the reviewer sees next.

```bob-task
- [ ] #task Harden the cold frame before the frost [fresh:: 2026-10-13] [refresh:: 7] ^harden-frame
- [ ] #task Order seed-starting mix ^seed-mix
```

The first row was confirmed a week ago on a seven-day interval and is due again. The second row has no stamp and is NEW. Neither row changes lanes when review opens; both simply appear in the walk.

## The READY view and lane pressure

The READY view excludes review buckets while whole-lane pressure remains visible. NEW and ROTTEN rows are held out of READY so the reviewer clears them first, but the lane counts, caps, and dashboard pressure still reflect every open task. Freshness itself never silently changes a lane, a priority, or a schedule: stamping a task only records the confirmation, and even an overdue stamp leaves the checkbox, the schedule, and the priority exactly as they were.

## The twelve tiers in order

The morning walk visits one shared queue in explicit tiers:

| Order | Tier | What it holds |
| --- | --- | --- |
| 1 | PRE | Opening `#gtd #pre` checklist rows, resolved only by completion. Staged rows walk in configured stage order ahead of unstaged rows. |
| 2 | GMAIL | Due tasks linked to an email. A started or committed one joins only when a newer reply is waiting. |
| 3 | NEW | Other unconfirmed tasks. |
| 4 | PROJECTS | Visible `^prj` outcome trackers on their project cadence. |
| 5 | REVIEW | Started work whose agent returned, failed, or asked you something, due for its daily lane review. |
| 6 | REF | Due reading tasks that GMAIL and REVIEW left. |
| 7 | PENDING | Other started work due for its daily lane review. |
| 8 | NEXT | Other committed work due for its daily lane review. |
| 9 | RECURRING | Due recurring occurrences, never stamped. |
| 10 | TICKLER | Other scheduled returns and automatic unblock recoveries. |
| 11 | ROTTEN | Other expired confirmations. |
| 12 | POST | Closing `#gtd #post` checklist rows, resolved only by completion. Staged rows walk in configured stage order ahead of unstaged rows, so the Morning review stays last. |

Inside every tier except PRE and POST, the walk finishes one note's rows before it moves to the next note, starting with the note that holds the most urgent row.

GMAIL only gathers. An email task would be due anyway, as NEW, PENDING, NEXT, TICKLER, or ROTTEN, and its answers work exactly as they do in that tier. Seeing the email tasks together, right after the opening chores have brought in the mail, is the whole point.

REVIEW only gathers too. Its tasks are PENDING ones, due on the same day and answered the same way. They walk first so that finished work gets your answer before work that is still moving.

REF only gathers as well. A reading task comes due by the same rules as any other task, and its answers work as they do in the tier it came from. It walks after REVIEW because closing work there can close the report about it, so you meet only the reading that is left.

Pending and Next come due daily under their lane intervals (default one day; turning an interval off walks that lane off). PROJECTS has its own project cadence and is never disabled by a lane switch. Due recurring occurrences walk in RECURRING and complete into their next occurrence instead of taking a stamp. Review order differs from dashboard grouping on purpose: the walk is a structural review sequence, while the dashboard groups work for doing.

Detailed eligibility, intervals, and comparators live in the freshness contract. The model here is only that due work walks in tier order, a stamp taken today drops the row from the walk, and nothing else about the task moves.

## Answering the walk

The human choices are small: confirm, change, defer, link, release, complete, or drop. Putting a task in today's Pomodoros answers for it too, whether the walk asked or not: the link confirms the task, so it stays out of the walk for the rest of the day even after its Pomodoro closes. Ordinary resolving answers on the row the walk just landed on advance the walk exactly once to the next remaining review item: closing the task, consuming its link, releasing it, or resolving it through a Task Card commit. A task move follows the moved task to its destination note and parks the walk, so the next step resumes at the moved row's walk neighbour. Alt+F confirms without advancing and is the stay answer.

Keeping a due task unchanged is a small decision, so Bob asks for the reason. A due keep on a WIP (`[/]`), Next (`[*]`), or Ready task asks why it should stay where it is and records the answer — or `🤷 no reason given` for a blank Enter — as a dated entry under the task's `🥀 **ROTTEN LOG**` child, in the same write as the stamp. The entry names the rung and the streak, as in `kept 2× in Next`. Esc writes nothing. The entry count is display-only history: it never resets like the keep streak, and nothing reads it to change decay, lanes, or schedule.

Each rung allows a set number of due keeps in a row. The next one opens a decision card instead of stamping: step the task one rung down (WIP to Next to Ready, then down the priority levels), let it stay and restart the count, reword it, or drop it. Nothing decays on its own; the task changes only when you choose.

Some keeps only stamp, with no question and no count: a NEW task, a task that is not due yet, a WIP or Next task linked under today's open Pomodoro, a second keep on the same day, and a WIP task [in REVIEW](../plan.md#the-review-lane). That last one is not stalled: its agent is waiting for you. A keep on an unblock tickler also leaves the streak unchanged. A WIP or Next task that was never stamped is not NEW, so its first due keep asks. Exact keep counting and card behavior belong in the [freshness contract](../freshness.md#2a-keep-streaks-and-task-decay).

## Related

- [Your first Bob day](../start/first-bob-day.md) — confirm work during morning review.
- [Tasks and lanes](tasks-and-lanes.md) — why review never changes the checkbox.
- [Today and the Pomodoro ledger](today-and-the-pomodoro-ledger.md) — how Today rows enter review.
- [Understand Bob](index.md) — the eight nouns and where freshness fits.
- [Task freshness](../freshness.md) — the authoritative review queue, tiers, and schema.
- [Plan budget, Today, and lanes](../plan.md) — how Today and lanes relate to review.
