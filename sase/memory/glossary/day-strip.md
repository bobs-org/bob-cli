---
keyword: Day Strip
aliases:
  - "day stats"
---

The [[stats-strip]] of a daily note: the read-only daily Stats summary at the top
of the `bob-plan` block on canonical daily notes, above the badges, in Live
Preview and Reading view, or wherever a `bob-day-stats` fence embeds it. Its contents: six
facts (Worked, Reviewed, Done, Created, Review closed, and Gaps), each numeric
one over a quiet `typical` line (the median of the seven days before, with a
▲/▼/= mark once the day is finished). The Gap Time fact includes its open-gap
hint while today is in progress. A day ribbon shows the span from the first
timed session to the last, with on-clock and off-clock sessions as beads,
closed gaps as bare thread, and a live open gap ending at the now tick. Then
come a [[root-parent]] lane and a [[task-type]] lane, each a legend over a
full-width bar, shown together or one at a time by the bars switch; bob owns
every value and it never writes the note. `## Pomodoros` no longer repeats its
total. Facts, ribbon, and bars open the [[stats-dash]] with the day pinned.
"Day stats" in UI copy (`Toggle Day stats`, `stats.day_strip`).
Not the [[morning-gtd-review-footer]].

A [[bank-badge]] may follow this strip for the same day.
