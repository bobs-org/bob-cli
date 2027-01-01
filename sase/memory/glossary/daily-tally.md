---
keyword: Daily Tally
aliases:
  - tally
  - daily tallies
  - custom daily stat
summary: >-
  A whole number Bob keeps as a property of one day's note, such as `commits: 84`.
origin: requested
scope: project
---

A whole number kept as a property of one day's note, such as `commits: 84`. The list
`stats.numbers` sets each tally's ID, label, optional source, and order, up to six. An
empty list turns them off. For a tally with a source, `bob nightly` collects the number
overnight for the finished day, on the host named in `stats.collect.host`. You can also run
`bob stats collect` there by hand.

Most tallies count something, such as commits, plans, or beads, and a period adds up its
days. A percent tally, such as average agent capacity, is an average, and a period takes
the mean of its days. Bob works out period values when it reads them and never stores them.
A tally that could not be collected stays blank and shows `–`, never 0. A collected tally
belongs to Bob, so the property panel shows it read-only. One with no source is typed by
hand.

A tally can have up to two details, the quiet line that explains it: `44 queued · 2h 55m
avg wait` under `66%`. They are properties and metrics too, collected together with their
tally, but they do not count toward the six.

Tallies show in the tinted band under the six facts of a [[day-strip]] or [[stats-strip]],
and today's note shows yesterday's on one line. A percent tally is drawn as the
[[capture-panel]]'s capacity chip. Each tally is also a metric on the [[stats-dash]].

It is not one of the six facts, which Bob works out from the vault, and it is not a
[[bank-badge]]. The config key and the JSON list are still called `numbers`.
