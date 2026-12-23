---
keyword: Today Walk
aliases:
  - t walk
  - today bracket walk
summary: The ]t / [t bracket walk over open tasks linked under today's open Pomodoros, grouped by Pomodoro (]T / [T).
---

The `t` bracket walk over open `#task` definitions linked under today's open
[[pomodoro]]s: `[t` / `]t` step through walked tasks in first-occurrence ledger
order (wrapping), `[T` / `]T` jump to the first walked task of the previous / next
occupied open Pomodoro (cycling), and `[[` / `]]` and `[{` / `]}` repeat them while
`t` is the selected family in `[[ s t w a n b ]]`. Membership mirrors
[[decisions:today-is-read-from-the-ledger]]: dedicated first-child [[task-link]]s
under open Pomodoros resolving to a unique open `#task`, deduplicated by task
identity while keeping pure ledger order (`running_behavior = running_entry`).
[[snoozed-task]]s stay out until woken into a live link.

Origin resolution checks five tiers: a walked task under the cursor; a cursor inside
today's `## Pomodoros` (`daily_pomodoro_origin = dive`: a [[task-link]] lands on its
linked task, and an open Pomodoro header or non-link child enters its first or last
walked task); a live same-day anchor; an anchor-gap neighbor after a close, unlink, or
snooze; and cold start (forward `]t` / `]T` enter the running Pomodoro first when
active, else the first walked task; `[t` / `[T` enter from the end). Each landing
shows a toast tinted by the Pomodoro's [[task-type]] hue and updates the `t` panel of
the [[walker-footer]].

Like [[link-walk]] (`n`), `t` is strictly read-only and navigation-only: it never
stamps [[task-freshness]], creates daily notes, auto-advances, or mutates `]s` or
`]w` walk state.

Unlike `n`, `t` carries selector attention: the letter is red exactly while the TODAY
badge is red. The excess is the counted links over the cap (2 at `12/10`), which Mac
Capture shows beside `t`. That meter counts planned links, not walk stops. Unresolved
and prose links count though `]t` cannot land on them, and off-clock tasks are walked
but not counted. See [[decisions:today-walk-follows-the-badge]] and
`docs/reference/plugins/bob-navigation-hotkeys.md#today-walk`.
