---
keyword: Today Walk Follows The Badge
summary: The `t` mark is lit exactly while the TODAY badge is red; its count is the counted links over the cap, and Mac Capture reads it from the saved agenda.
aliases:
  - t attention
  - today excess
metadata:
  status: accepted
  decided: 2026-12-21
---

**Applies to.** bob-cli `bob walks` and `bob capture-pomodoros --tasks`; the
bob-ledger-tools `t` push and the bob-navigation-hotkeys selector (`api.walkMode` v9
and later); Bob Mac Capture's idle-agenda `t` mark.

**Claim.**

1. **`t` follows the badge.** It is lit exactly while the TODAY badge is red: the
   saved plan budget's `links` meter is over its cap. At the cap the badge is magenta
   and `t` is quiet. A missing note or section is unavailable, never a zero.
2. **The count is the excess.** `counts.excess = max(0, links − cap)` is how many
   counted links to take off today's plan to reach the cap. The shared label is
   `Today: 12/10 links · 2 over limit`, in the same `over` red as `w`.
3. **It measures the plan, not the walk.** Unresolved and prose links can light `t`
   when `]t` has no stop. A long walk of off-clock tasks can be calm.
4. **The mark travels with its badge.** Bob writes the same `today_walk` object to
   both reports from one projection. Mac Capture reads `t` only from the saved agenda,
   beside the `plan_budget` that paints the badge, and shows it only when their links
   and cap match. Obsidian pushes `t` from the cached budget behind its own badge.
5. **The walk is unchanged.** `t` stays read-only, and `n` stays quiet.

**Why.** Bryan's 2026-12-21 request: highlight the Today walk indicator, in Obsidian
and the capture panel, whenever the TODAY badge is red, much like the other walks'
highlights and counts. Rejected alternatives:

- **Count walk stops, Today tasks, or sessions.** Each differs from the badge, because
  the badge counts distinct on-clock links in open, nonexempt entries.
- **Have the Mac read `t` from `bob walks`.** The agenda and the whole-vault walks
  report finish independently, so a cached 12/10 warning could sit beside a fresh
  10/10 badge.
- **Add `t` to the `walks` array.** That array stays exactly `s`, `w`, `b` for
  positional clients and installed Macs that require schema 1.
- **Compute the excess in Swift.** That breaks
  [[decisions:mac-capture-is-a-thin-client]].

**Cost.** One optional JSON object in two reports. `t` can be red with nowhere to land,
so the footer has to say `No walkable tasks`. The Obsidian badge has its own budget
reader, so a counting difference from Bob moves both its badge and its `t`.

Evidence: approved plan `plan:202612/today_walk_attention.md` (epic `bob-cli-129.1`);
bob-cli `55bf1493`, bob-plugins `d4fd1e04`, and bob-mac-capture `64eb0e17` with green
macOS CI run `51025867326`; vectors T1–T8 in `docs/walks.md`, backed by
`tests/fixtures/walks/today-attention.json`.

**Reopens when.** The badge's red threshold or link-counting rule changes, Today gains
a limit other than links, or the agenda stops carrying `plan_budget`.

Partly supersedes [[decisions:idle-capture-mirrors-walk-attention]]: it retires only the
three-family restriction in claim 2. Membership still follows
[[decisions:today-is-read-from-the-ledger]].
