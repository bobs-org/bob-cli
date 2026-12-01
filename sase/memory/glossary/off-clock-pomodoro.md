---
keyword: Off-Clock Pomodoro
aliases:
  - off-clock session
  - untracked pomodoro
  - untracked session
---

A [[pomodoro]] whose time Bob records but keeps off the work clock — lunch, the gym, school pickup. Its timespan carries `[off:: Nm]` where a worked session carries `[t:: Nm]`: `- [x] (**1200-1300** [off:: 60m]) — MEET`. A session goes off the clock exactly when it keeps at least one [[task-link]] and every one resolves off-clock: `#off` (deprecated `#offclock`, `#off-clock`, `#untracked`), an inherited area/project `offclock: true`, or a matching `offclock_types` list on the nearest policy note; `#on` and `offclock: false` remain overrides; an unlinked session, an unresolved link, or one on-clock link keeps the whole session worked. Writers decide when they write the span (starts, closes, and `bob gcal sync` for an off-clock [[event-task]]); a closed row's key is history, and later tag, type, root, or note-policy edits are reported, never applied. An ended off-clock [[event-task]] nobody started — tagged or inherited — settles into one on the next `bob task reconcile`. Worked, Sessions, `bob pomodoro --worked`, and the [[day-strip]] facts leave it out; its [[root-parent]] still receives its minutes. The Off-clock and Total clocks of `bob stats -k` and the [[stats-dash]] count it, grouped by [[root-parent]] like any session. Drawn dashed; `◌` in text. A bare closed `(**HHMM-HHMM**)` row is an older off-clock session counted by its span. Not a `()` placeholder, a Stats day before tracking began (`not_tracked`), or the tracked-task mark on a `#task` row. See [[decisions:off-clock-note-defaults-filter-by-task-type]].

Off-clock sessions occupy their full timed interval in the [[gap-time]] ledger
calculation, including a settled Event Task's buffered span; they reduce the
visible gap without increasing Worked. Gap Time counts overlapping on-clock
and off-clock intervals once. Reconcile settles ended off-clock Event Tasks
under unstarted placeholders using the buffered span, trimmed to avoid an
on-clock session overlap; see [[decisions:settled-events-fill-their-buffers]].
