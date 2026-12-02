# Gap Notes: what filled each gap

A Gap Note is one short line saying what filled an uncovered stretch of a
day's [Gap Time](gap-time.md) ("lunch + school pickup", "Slack rabbit
hole"). It is a column-0 row `- **HHMM** TEXT` in the daily note's `##
Gaps` section, which sits last and is created with the first note. The
bold minute is a **pin**, the same clock identity an `x=~HHMM` fill uses.
Bob joins each pin to the gap containing it at read time, so a note
follows its gap through renumbering, a growing open tail, and later
fills. Several pins may split one long gap; each owns the minutes up to
the next. Indented children hold detail.

A Gap Note explains time; it never records it. Span, tracked time, Gap
Time, coverage, and Worked are identical with or without notes. To record
the time instead, fill the gap, usually with an off-clock session; the
note card offers both. A pin that a later session covers is _covered_:
kept, shown muted, never moved.

This page is the contract. The Rust side is `src/native/gap_notes/`
(`parse.rs`, `write.rs`, `join.rs`, `insight.rs`, `cli.rs`, and
`vectors.rs`). The grammar owns the section grammar and row writer; the
read-time join attaches pins to the day's `DaySpan` and publishes notes on
every `day_span` producer. `bob gaps` lists and writes notes, and Log Recall
indexes their phrases in the `gap` kind. Remaining painted surfaces land in
later phases. The machine-readable parity vectors live in
`tests/fixtures/gap_notes/vectors.json`: Rust runs `rows`, `write`, and
`join`; the JavaScript twin in bob-ledger-tools runs `rows` and `write`
verbatim.

## Row grammar

The section is the first `## Gaps` H2 in the note. It ends at the next
`## ` heading or at end of file. It is fence-aware and frontmatter-aware,
like the Pomodoros section range. A canonical writer form is a bare
`## Gaps`; trailing text after the name still opens the section, for
consistency with the Pomodoros heading rule. Later duplicate sections are
linted (`duplicates`) and their rows are still read, because notes are
authored prose and must never be silently ignored; writers touch only the
first section.

A note row is `- **HHMM** TEXT`, at column 0:

- On read, `HH:MM` and `H:MM` inside the bold are accepted. Writers
  normalize to `**HHMM**`.
- TEXT is one nonblank line of inline Markdown. Writers refuse blank
  text, newlines, and text over 200 characters (the Log Recall cap).
- Child bullets are the note's authored detail and travel as a subtree.
  They are indented by construction, so they never parse as independent
  rows.
- Writers keep rows sorted by pin, with ties in file order.
- A row on an already-seen pin is flagged `duplicate_pin`: the first in
  file order owns the slice and later ones get 0 minutes. Writers
  replacing a pin replace the first.
- Over-long rows parse as notes with `too_long` set, so they stay
  visible instead of dropping out of the join.
- Malformed rows, extra row text, missing text, bad pins, struck rows,
  rows inside fences, and indented row-like text are reported
  (`malformed`, `indented`) and never executed.

A note row never creates a task mention: it is note prose.

## Writer rules

The writer API covers three operations. `upsert(pin, text)` replaces the
text when the pin already exists, keeping the children, and otherwise
inserts sorted. `clear(pin)` removes the row and its children, and removes
the heading when the section empties. `create` happens implicitly on the
first upsert: the section is appended at end of file, separated from the
content above by one blank line.

Placement keeps the section trailing on purpose: writers insert right
after `## Pomodoros` only for Snoozed, so Gaps stays last either way.
`Gaps` is a structural H2, never a user drawer, and no other ledger
writer treats the section as task context. A managed clear that leaves
the section with no nonblank lines removes the heading too; a hand-left
empty heading is tolerated, and the daily template does not change: the
section stays lazy.

Every refusal writes nothing: `empty`, `multiline`, or `too_long`. A
clear for a pin with no row is a no-op returning the preimage unchanged.

## Configuration

A new `gaps:` namespace takes `note_prompt: 15` (whole minutes 1–240, or
`off`). The value is the floor for note offers, ghost rows, `-u`, and
`noteworthy`. With `off`, offers stop and the read-time rules fall back
to the five-minute numbering rule. Invalid values exit 2 before mutation,
naming `gaps.note_prompt` like other config errors. See [Bob
configuration](reference/configuration.md#gaps).

## CLI

`bob gaps` and `bob gaps list` show the selected daily note's colored
timeline ribbon and one row per settled gap, plus today's live open tail.
`-D/--date DAY` accepts `today`, `yesterday`, `YYYY-MM-DD`, `YYYYMMDD`,
or a canonical daily-note path. `-u/--unnoted` keeps only unnoted gaps at
or above `gaps.note_prompt` (or five minutes when offers are off). Noted
rows carry their text; covered and outside pins remain under **Not on a gap**
with their reason. Only the first unnoted row shows the `bob gaps note`
teaching hint.

`-r/--range RANGE` adds **Where the gaps went** phrase totals. It uses Stats
range syntax and includes complete displayed days only. Phrases share Log
Recall's normalized key, rank by attributed minutes, and show the number of
note slices and minutes. The `unnoted` row is last. Stats JSON exposes the
same aggregation as `gap_time.by_note`, with the top ten phrases followed
by `unnoted`.

`-f/--format json` returns schema version 1 with the shared `day_span`
block, `gaps[]` entries and their note slices, `covered`, `outside`, and
`warnings`. Each gap includes `noteworthy`; the separate live tail is
marked `open`.

`bob gaps note [OPTIONS] -- TEXT` writes one phrase to the selected day.
Without `-a/--at HHMM`, Bob chooses the day's latest unnoted gap, including
the open tail. An explicit pin must be inside a gap. Repeating an exact pin
replaces its text and keeps its children. `-c/--clear -a/--at HHMM` removes
the note slice holding that pin; an exact-pin row can also be cleared after
a later session covers it or moves it outside the span. `-d/--dry-run`
previews without writing. `-D/--date DAY` enables past-day notes.

The writer reports `gap_note_pin_covered`, `gap_note_outside_span`,
`gap_note_future`, `gap_note_empty`, `gap_note_multiline`,
`gap_note_too_long`, `gap_note_no_gap`, and `no_daily_note`. Pin refusals
include the nearest gaps when any exist. JSON success has `schema_version`,
`ok`, `date`, `note` (`at`, `text`, `line`, `start`, `end`, `minutes`, and
`open`), `replaced`, `cleared`, and `dry_run`.

After `--`, the TEXT completion offers phrases from the Log Recall `gap`
catalog in frecency order. Completing a phrase never writes it into the
note; Enter submits the exact text to `bob gaps note`.

## Conformance vectors

`tests/fixtures/gap_notes/vectors.json` owns three groups with documented,
language-neutral schemas (`schemas` in the fixture file):

- `rows`: parse and diagnostics — section boundaries, CRLF, fences and
  frontmatter, duplicate sections, duplicate pins, too-long rows,
  malformed and indented rows, children subtrees, colon pins.
- `write`: upsert and clear plans — section creation on an empty and a
  nonempty note, sorted insert, replacement that keeps children, first-pin
  replacement on duplicates, clear that keeps or drops the section, the
  three refusals, the missing-pin no-op, and CRLF preservation.
- `join` (Rust only): a daily note plus `now` and the noteworthy
  threshold, giving attachments and slices, covered notes, outside
  reasons, and the noted / noteworthy counts. Cases include a fill that
  splits a gap, a deleted session that merges two noted gaps, a later
  edit that covers a pin, and an unbracketed open tail.

The typed loader (`vectors.rs`) rejects unknown groups, runners, and
modes instead of skipping them.

Plugins copy the fixture byte-for-byte into their
`scripts/fixtures/gap_notes/` and run the `rows` and `write` groups
verbatim. The `join` group is Rust-only until a later plugins phase.
