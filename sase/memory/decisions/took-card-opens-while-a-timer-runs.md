---
keyword: Took Card Opens While A Timer Runs
aliases:
  - took card with a running timer
  - before the running pomodoro
  - took before running
summary: >-
  An open timed Pomodoro no longer suppresses the Took card: a task planned under a
  `()` placeholder still asks, offering time before the timer when ending now overlaps
  it, and `0` joins the running Pomodoro.
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** `bob-cli` (`past_record`, `capture -T`), `bob-plugins`
(`task-status-cycler`, `bob-ledger-tools`), Bob Mac Capture (renders Bob's slots
unchanged under [[decisions:mac-capture-is-a-thin-client]]), and vault daily notes.

**Claim.** An open timed Pomodoro does not by itself refuse the Took card. The other
rules of [[decisions:closing-a-planned-task-asks-how-long-it-took]] still hold.

- **Source.** The task needs one live dedicated link under an open `()` placeholder
  today. If any live link to it is already under an open timed Pomodoro, even a future
  one or beside a placeholder match, the close refuses `running_session`, opens no card,
  and retires the link as before.
- **Slots.** A row is running when it is open and timed and starts strictly before the
  current minute, even if overdue. `now` is left out only when a running row overlaps
  the rounded five-minute window. `before_running` (`before PLAN 1025`) is always
  offered while a row is running, right after `now` when both exist. It ends where the
  earliest running row starts. If a closed Pomodoro ends exactly there, the answer trims
  that Pomodoro after a confirmation, or refuses when nothing would be left of it. On
  timer days the default is one block in the first slot.
- **`0` joins the timer.** The struck link and its children move into the first open
  timed Pomodoro that has a child, in document order, if that row is running. Otherwise
  Bob consumes the link as on an idle day. No minutes are added either way. Bob's
  `zero.label` tells the client which will happen, and `zero.guard` makes a changed
  destination refuse with `took_zero_changed` before anything is written.

**Why.** The no-card rule rested on zero relocations into a running row since
2026-11-16. From 2026-12-17 to 2026-12-29 the vault's Git history shows at least four
planned closes whose link silently joined a running PLAN Pomodoro, one struck under its
placeholder with no time, and four typed past records (13 tasks) placed before the
running row. The work usually belongs just before the timer, and only a typed `x=` could
put it there.

Rejected alternatives:

- **Open the card for a link already under a timed Pomodoro (`running_links = yes`).**
  That link already sits with the time it belongs to, so its close stays as it was.
- **`0` always consumes the link (`running_zero = consume`).** The closed task would
  leave today's plan even though a running Pomodoro can hold it, which is where such
  links went before.
- **Always offer ending now.** Its window would overlap the timer.

**Cost.** Obsidian must wait for Bob's answer before opening the card on a timer day
until that `bob` executable has proved it knows the rule, because an older `bob` still
refuses. The eligibility rule stays mirrored in both repositories through shared
vectors.

**Reopens when.** Closes of links already under a timer often need their own past
record, or `0` often joins a Pomodoro the task did not belong to.

**Evidence.** `plan:202612/took_card_running_timer.md` (bead `bob-cli-1a4`, reviewer
decisions `running_links = no`, `running_zero = join`), including its vault census and
the reported 2026-12-29 10:30 close. Related:
[[decisions:gap-fill-tokens-pin-the-clock]],
[[decisions:consumption-keeps-notes-and-recorded-time]], and
[[decisions:took-record-carries-only-closed-task-links]].

Supersedes in part [[decisions:closing-a-planned-task-asks-how-long-it-took]].
