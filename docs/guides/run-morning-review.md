---
title: "Run the morning review walk"
description: "Inspect today's review queue, walk each due row, and keep or resolve with explicit gestures."
tags:
  - CLI
  - Obsidian
---

# Run the morning review walk

This guide walks today's freshness review queue. The CLI lists the due rows;
Obsidian is where you keep, complete, or skip them. A stamp records that the
task still needs doing as written. It does not change the task's lane.

## Before you start

Install the CLI, open the vault in Obsidian, and enable **Bob Ledger Tools**
and **Bob Navigation Hotkeys**. The walk keys below are the plugin defaults
and the Vim `]s` / `[s` bindings documented with them.

## 1. Inspect the queue

```bash
bob freshness -b /path/to/vault
```

```text { .no-copy title="Output" }
bob freshness - Tue 2026-10-20 - every 7d - pending 1d - next 1d - keeps 3

  REVIEW 6 due - 1 pre - 0 gmail - 2 new - 0 projects - 0 in review - 0 ref - 1 pending - 0 next - 0 recurring - 1 tickler - 0 rotten - 1 post - ✓ 0 today

  PRE 1
    gtd_daily.md:1                  #gtd #pre Import inbox tasks from Google Keep  Checklist · complete to resolve

  NEW 2
    garden.md:8                     Water the seedlings                       created 2026-10-20
    mac_inbox.md:4                  Sharpen the shears                        created 2026-10-20

  PENDING 1
    workshop.md:12                  Oil the hinges                            due today - fresh 2026-10-19- every 1d (pending)

  TICKLER 1
    garden.md:20                    Order compost                             tickler - scheduled 2026-10-20 - fresh 2026-10-01

  ── review closeout ──

  POST 1
    gtd_daily.md:20                 #gtd #post Morning review                 Closeout · complete last
```

Confirm the `REVIEW N due` total and the tier groups. The walk order is PRE
→ GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING →
TICKLER → ROTTEN → POST.
Empty tiers keep a `0` on the REVIEW line but get no group.
`bob freshness list --limit 10` shortens the printed rows; counts still
cover the whole vault.

## 1a. Order PRE and POST with stages

PRE and POST rows walk in file order unless you stage them. Tag a row with
its stage right after the checklist tag (`#task #gtd #pre #browser`), list
the stages in walk order under `freshness:` (`pre_stages: [terminal,
periods, browser]`), and the walk follows the list: staged rows first, in
list order, then everything unstaged. Reorder by editing the list, never by
moving rows. Staged rows show their stage in `bob freshness` (`TERMINAL 1/2
· complete to resolve`) and the tier heading names the order (`PRE 9 ·
terminal → periods → browser`).

## 2. Enter the walk in Obsidian

Press `]s` or `Ctrl+Alt+J` to land on the next due row (`[s` /
`Ctrl+Alt+K` go backward). `]s` from outside starts at PRE when PRE is due.
`[S` / `]S` cycle occupied review groups and always land on the destination
group's first due task. From ROTTEN, `]S` jumps to POST's first row. The
status-bar walker footer's `s` review panel shows the remaining due count
and the current tier while `s` is the active bracket walk and the cursor is
on a queue row (off-`s`, a quiet dot on the selector's `s` marks due review
commitments).

Confirm the caret is on the same note and line `bob freshness` listed, and
that a landing toast names the tier. Obsidian keeps its note order for the
day, so once you answer rows or tasks change, a fresh `bob freshness` can list
the notes in a different order.

## 3. Keep or resolve the landed row

On the row `]s` just landed on, pick one explicit answer:

- **Keep and stay:** Press `Alt+F` and confirm any prompt to stay on the row.
- **Keep and advance:** Press `Ctrl+Alt+F` and confirm any prompt to move
  to the next remaining due row.
- **Skip without answering:** `]s` leaves the row due.
- **Complete a PRE/POST checklist row:** `Ctrl+Enter` completes it. From the
  last PRE row it lands on the next review group's first due row; it never
  steps from a lane row onto POST. `Ctrl+Alt+F` completes and advances the
  same way. Checklist rows are never stamped.

A counted keep asks why the task stays in its lane or priority level. A keep on
a REVIEW row does not count: it only confirms the task and says `in review · not
counted`.
Enter a reason; blank Enter logs `🤷 no reason given` in the Rotten Log,
and Esc cancels. On a decay card, Enter accepts the recommendation. To keep
the rung and restart its count, press Alt+F, optionally type a reason, then
Enter. See
[Task decay](../freshness.md#2a-keep-streaks-and-task-decay).

An inbox task asks where it goes before a non-closing answer writes. After
each keep, `bob freshness` drops that row from today's queue.

Walk GMAIL through TICKLER until the notice says commitments are done. GMAIL
holds the due tasks linked to an email, and each row says why it is there:
`↩ Ada · 9d` is a reply that came nine days ago. REVIEW holds the due In Progress
tasks whose agent is waiting on you: `bob-cli-16i · to review · 9h` came back nine
hours ago. REF holds the due reading tasks, after REVIEW because closing work there can
close its report too. Each row starts with why it is due, such as `New` or `in WIP`.
Answer all three as you would any other due row. ROTTEN is optional upkeep.
Finish POST last.

## If it goes wrong

If `]s` returns to a row you already left, that row is still the current
review task; press `]s` again to step from it, or `<C-o>` to jump back. A
fast second press during the short settle window can skip a row; `[s`
recovers it. `Ctrl+Shift+M` [moves the task or files it as a
note](move-or-file-a-task.md), and does not advance the walk: the cursor follows it,
and the next `]s` goes on from where it was.
Do not run `bob freshness seed`; the one-time cutover already ran.

## Related

- [Task freshness](../freshness.md)
- [bob freshness](../reference/cli/freshness.md)
- [Bob Navigation Hotkeys](../reference/plugins/bob-navigation-hotkeys.md)
- [Keep Ready lanes under their cap](keep-ready-under-cap.md)
- [Continue in Obsidian](../start/obsidian.md)
