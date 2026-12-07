---
title: Gap Note
aliases:
  - noted gap
  - gap annotation
---

One short line saying what filled an uncovered stretch of a day's
[[gap-time]] ("lunch + school pickup", "Slack rabbit hole"). A Gap Note is a
column-0 `- **HHMM** TEXT` row in the daily note's trailing, lazy `## Gaps`
section. The bold minute is a pin, the same clock identity an `x=~HHMM` fill
uses. Bob joins each pin to the gap containing it at read time, so the note
follows its gap through renumbering, a growing open tail, and later fills.
Several pins may split one long gap; each owns the minutes up to the next.
Indented children hold detail.

An **empty gap bullet** is a column-0 `- **HHMM**` row in `## Gaps` with no text:
Bob-owned scaffolding for a settled unnoted gap of at least `gaps.note_prompt`
minutes (default 15; `gaps.track_empty` opts out). It stores no range or duration,
never counts as noted, never wears a `◦` ring, never suppresses offers, and never
enters Log Recall. Adding text — by card, keymap, `bob gaps note`, or typing on
the line — turns it into a Gap Note in place. When a fill or edit covers its gap,
shifts the start, or shrinks it below threshold, Bob silently re-pins or prunes a
childless bullet; a row with text or children is human prose and is never deleted.
It is not a skip marker, ghost widget, hand-typed blank for an authored write, or
fill. See [[decisions:empty-gap-bullets-track-unnoted-gaps]].

A Gap Note explains time; it never records it. Span, tracked time, Gap Time,
coverage, and Worked are identical with or without notes. To record the time,
fill the gap, usually with an [[off-clock-pomodoro]]; the note card offers both.
When recorded time covers a pin, the note moves forward to the rest of its
stretch; a note whose whole stretch is recorded is spent: kept, shown muted,
never deleted.

After a start or unplaced `x=` tail record settles a gap, or a late close leaves
an open tail, Bob offers one optional card after the write lands when the gap is
at least `gaps.note_prompt` minutes (default 15) and has no note. USED BEFORE
suggestions come from the Log Recall `gap` kind. Esc or blank Enter skips and
writes nothing. Noted gaps wear a hollow ring (`◦`) on ribbons that draw
individual gaps. `bob gaps` lists and writes notes for any day.

Not a [[work-log]] entry, a Pomodoro note (`%n`), a [[note-bullet]], a
[[snoozed-task]] row, a private event note, or a fill. See `docs/gap-notes.md`.
