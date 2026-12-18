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
note card offers both. A Gap Note's time is where its stretch starts.
When recorded time covers the pin, the note moves forward to the first
minute of its stretch that is still unrecorded (see Following covered
notes below). When nothing of its stretch is left, the note is spent:
kept, shown muted, never deleted.

This page is the contract. The Rust side is `src/native/gap_notes/`
(`parse.rs`, `write.rs`, `join.rs`, `follow.rs`, `sync.rs`, `insight.rs`,
`offer.rs`, `cli.rs`, `vectors.rs`, and `follow_vectors.rs`). The grammar
owns the section grammar and row writer; the read-time join attaches pins
to the day's `DaySpan` and publishes notes on every `day_span` producer.
The follow engine moves covered notes forward to the rest of their
stretch. The empty-bullet planner inserts, prunes, and re-pins childless
Empty rows. The offer engine decides when a start, unplaced `x=` tail
record, or late close earns a Gap Note card. `bob gaps` lists and writes
notes, and Log Recall indexes their phrases in the `gap` kind. Remaining
painted surfaces land in later phases. The machine-readable parity
vectors live in `tests/fixtures/gap_notes/vectors.json`: Rust runs
`rows`, `write`, `join`, and `offer`; the JavaScript twin in
bob-ledger-tools runs `rows` and `write` verbatim. The Rust-only follow
vectors live in `tests/fixtures/gap_notes/follow_vectors.json` (`move`,
`follow`, and `sync`).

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
- A pin-only row `- **HHMM**` with nothing but whitespace after the
  closing bold is an **Empty** row: Bob-owned scaffolding for an unnoted
  gap. It carries no text and never joins as an authored note. Colon
  pins and trailing whitespace read as Empty too; writers emit four
  digits. It may hold indented children, which then count as human
  prose that Bob never deletes or moves.
- Child bullets are the note's authored detail and travel as a subtree.
  They are indented by construction, so they never parse as independent
  rows.
- Writers keep rows sorted by pin, with ties in file order.
- A row on an already-seen pin is flagged `duplicate_pin`: the first in
  file order owns the slice and later ones get 0 minutes. A Note always
  owns its pin over an Empty row, whatever the file order; Empty-vs-Empty
  still goes by file order. Writers replacing a pin replace the first.
- Over-long rows parse as notes with `too_long` set, so they stay
  visible instead of dropping out of the join.
- Malformed rows, extra row text, bad pins, struck rows, rows inside
  fences, and indented row-like text are reported (`malformed`,
  `indented`) and never executed.

A note row never creates a task mention: it is note prose.

## Writer rules

The writer API covers four operations. `upsert(pin, text)` replaces the
text when the pin already exists, keeping the children, and otherwise
inserts sorted. When the pin holds an Empty bullet instead, the upsert
transforms it in place — keeping its children — and a Note at the same
pin wins when both exist. `clear(pin)` removes the row and its children,
and removes the heading when the section empties; it also removes an
exact-pin Empty row, preferring the Note when both exist. `move_pin(from,
to)` replaces only the row's bold clock token with canonical `**HHMM**`,
preserving the suffix after the closing bold marker, children, CRLF/LF,
and the original final-newline state byte for byte, and moves the subtree
to its sorted slot with the same `insert_index` rule `upsert` uses. Empty
rows move like notes, and a childless Empty row at the destination never
blocks a Note move: the move removes it. `create` happens implicitly on
the first upsert: the section is appended at end of file, separated from
the content above by one blank line.

Placement keeps the section trailing on purpose: writers insert right
after `## Pomodoros` only for Snoozed, so Gaps stays last either way.
`Gaps` is a structural H2, never a user drawer, and no other ledger
writer treats the section as task context. A managed clear that leaves
the section with no nonblank lines removes the heading too; a hand-left
empty heading is tolerated, and the daily template does not change: the
section stays lazy.

Every refusal writes nothing: `empty`, `multiline`, or `too_long` for
upserts; `missing` (no exact row at `from`) and `taken` (`to` already
holds a row) for moves. A clear for a pin with no row is a no-op
returning the preimage unchanged. `from == to` is a move no-op.

## Empty gap bullets

An Empty bullet is **needs-note** when its pin is not a duplicate, lies
inside a settled gap segment (never today's live open tail), that gap is
at least `gaps.note_prompt` minutes long, and the gap holds no attached
authored note. It then carries its gap's geometry (`start`, `end`,
`minutes`). Every other Empty bullet is **stale**, with one reason:
`duplicate`, `noted`, `covered`, `open`, `short`, or `outside`. Empty
bullets never enter `attached`, `live`, `covered`, `outside`, `noted`,
`noteworthy`, `noted_minutes`, slice assignment, offer suppression,
`by_note`, or Log Recall. Offers and dismissals behave exactly as they do
without bullets. Wording is "needs a note" / "unnoted": never "missing",
never red.

Childless Empty bullets are Bob-owned scaffolding. The pure planner in
`sync.rs` keeps them true to the ledger:

- **Desired pins** are the start of each settled gap that is at least the
  threshold, has no attached authored note, and holds no Empty bullet
  with children. The set is empty when `gaps.track_empty` is false or
  `gaps.note_prompt` is `off`.
- **Prune** childless Empty rows in the first `## Gaps` section whose pin
  is not desired, including stale, duplicate, and off-start rows. A
  re-pin is a prune plus an insert. Empty rows with children, Note rows,
  malformed rows, and rows in later duplicate sections are never moved
  or deleted.
- **Insert** missing desired pins as `- **HHMM**` in pin order, using the
  same `insert_index` and lazy section creation as `upsert`. Skip a pin
  any remaining row already holds. Writers emit four digits.
- Drop the heading when the first section is left with no nonblank
  lines. Preserve CRLF/LF and the original final-newline state. The
  planner is idempotent and never creates a daily note.

`bob gaps sync [-b DIR] [-D DAY | -r RANGE] [-d] [-f human|json]` runs
that planner. Today is the default; `-D` is one existing daily note; `-r`
walks every existing daily note in a Stats range. Today uses the today
policy at now; past days use `DaySpanPolicy::past`. Each changed day is
written with the same preimage-checked atomic write `bob gaps note` uses
(`stale_note` on a racing edit). `-d` previews.

Human output prints `+ HH:MM needs note · HH:MM–HH:MM · duration` for
each insert and `− HH:MM pruned (reason)` for each prune, then a
summary. JSON `schema_version: 1` is
`{ok, dry_run, days: [{date, path, changed, added, pruned}]}`.

Read-side classification ignores `track_empty`. With tracking off, an
explicit `bob gaps sync` only prunes childless bullets — the cleanup
path for opting out.

| Writer | When | Days |
| --- | --- | --- |
| `bob gaps sync` | explicit | today, `-D`, or `-r` existing notes |
| capture | after follow and `-g`, when today's day file is already staged and changed (including dry-run previews) | today |
| `bob task reconcile` | after Gap Note follow, including a bullets-only write that heals a hand-deleted row | today |
| `bob gcal sync` | after every `plan_with_clock` that already rewrites the note (initial and locked re-plan); dry-run diffs include the bullets; an unchanged day never writes because of them | today and yesterday |

## Configuration

A new `gaps:` namespace takes `note_prompt: 15` (whole minutes 1–240, or
`off`) and `track_empty: true` (boolean). `note_prompt` is the floor for
note offers, ghost rows, `-u`, `noteworthy`, and new empty bullets. With
`off`, offers stop, the read-time rules fall back to the five-minute
numbering rule, and writers insert no new empty bullets. `track_empty:
false` is the same insert opt-out without disabling offers. Invalid
values exit 2 before mutation, naming `gaps.note_prompt` or
`gaps.track_empty` like other config errors. See [Bob
configuration](reference/configuration.md#gaps).

## CLI

`bob gaps check [-b DIR] [-D DAY | -r RANGE] [-f human|json]` is a
read-only lint for today's Gap Notes, one `-D` daily note, or every
existing daily note in a Stats `-r` range (including today when the range
contains it). `-D` and `-r` are mutually exclusive. A note without
`## Gaps` has no findings. Exit status is 1 for any error, 0 for a clean
or warning-only report, and 2 for usage errors.

Each finding includes its code, severity, source line, pin when available,
text, and explanation. Covered notes include their session; a ledger-proven
move also includes `move_to` and an exact fix command
(`bob gaps note [-b DIR] [-D DAY] -a FROM -m TO`). Other covered and
outside notes offer an exact clear command with the same vault and date
qualification. The vault flag appears only when `-b/--bob-dir` was
supplied, shell-quoted when it contains spaces. Rows that `bob gaps note`
cannot address safely — duplicates or rows in a later `## Gaps` section —
offer no destructive fix and name their line for a hand edit instead.
Row errors name the line and require a hand edit. `future`, `too_long`,
`duplicate_section`, and `stale_empty` are warnings; covered, outside,
duplicate-pin, malformed, and indented-row findings are errors. Reconcile
moves today's proven notes on its next run. Needs-note bullets are counted
in `counts.empty` and are not findings. Each stale bullet is a
`stale_empty` warning naming its reason, with `bob gaps sync [-b DIR]
[-D DAY]` for childless first-section rows and a hand-edit hint for rows
with children or prose on the pin.

`bob gaps` and `bob gaps list` show the selected daily note's colored
timeline ribbon and one row per settled gap, plus today's live open tail.
`-D/--date DAY` accepts `today`, `yesterday`, `YYYY-MM-DD`, `YYYYMMDD`,
or a canonical daily-note path. `-u/--unnoted` keeps only unnoted gaps at
or above `gaps.note_prompt` (or five minutes when offers are off). Noted
rows carry their text; covered and outside pins remain under **Not on a gap**
with their reason. Only the first unnoted row shows the `bob gaps note`
teaching hint. A gap holding a needs-note bullet shows a quiet `needs
note` marker instead. Stale bullets appear under **Not on a gap** with
their reason. A covered row appends `→ HH:MM` when a move is proven, and
the **Not on a gap** block ends with a hint to run `bob gaps check`.

`-r/--range RANGE` adds **Where the gaps went** phrase totals. It uses Stats
range syntax and includes complete displayed days only. Phrases share Log
Recall's normalized key, rank by attributed minutes, and show the number of
note slices and minutes. The `unnoted` row is last. Stats JSON exposes the
same aggregation as `gap_time.by_note`, with the top ten phrases followed
by `unnoted`.

`-f/--format json` returns schema version 1 with the shared `day_span`
block, `gaps[]` entries and their note slices, `covered`, `outside`, and
`warnings`. Each gap includes `noteworthy`; the separate live tail is
marked `open`. A covered row gains `move_to` when the ledger proves a safe
destination. A gap holding a needs-note bullet gains `empty: {at, line}`,
and the report gains `stale_empty: [{at, line, reason}]`; both are
additive and omitted when absent.

`bob gaps note [OPTIONS] -- TEXT` writes one phrase to the selected day.
Without `-a/--at HHMM`, Bob chooses the day's latest unnoted gap, including
the open tail. An explicit pin must be inside a gap. Repeating an exact pin
replaces its text and keeps its children; writing on an Empty bullet's pin
transforms it into a note in place, keeping its children. `-c/--clear
-a/--at HHMM` removes the note slice holding that pin — including an
exact-pin Empty bullet; an exact-pin row can also be cleared after a later
session covers it or moves it outside the span. `-d/--dry-run`
previews without writing. `-D/--date DAY` enables past-day notes.

`-m/--move-to HHMM` with `-a/--at FROM` moves one exact row and its child
subtree to a free pin inside a gap. It cannot be combined with clear or
TEXT. `-d/--dry-run` previews the move. A successful JSON receipt adds
`moved_from`; other note operations omit it.

`bob gaps sync [-b DIR] [-D DAY | -r RANGE] [-d] [-f human|json]` keeps
childless empty bullets true to the ledger. See Empty gap bullets above.

The writer reports `gap_note_pin_covered`, `gap_note_outside_span`,
`gap_note_future`, `gap_note_empty`, `gap_note_multiline`,
`gap_note_too_long`, `gap_note_no_gap`, and `no_daily_note`. Pin refusals
include the nearest gaps when any exist. JSON success has `schema_version`,
`ok`, `date`, `note` (`at`, `text`, `line`, `start`, `end`, `minutes`, and
`open`), `replaced`, `cleared`, and `dry_run`.

After `--`, the TEXT completion offers phrases from the Log Recall `gap`
catalog in frecency order. Completing a phrase never writes it into the
note; Enter submits the exact text to `bob gaps note`.

`bob gaps offer -l LINE` is the client protocol for surfaces that edit the
ledger themselves (Obsidian). It reads today's daily note and infers the
gesture from the row at LINE: an open row that has started counts as a
start; a closed row whose end is before now and is the day's latest end
counts as a late close; anything else returns `offer: null`. JSON is
`{schema_version: 1, ok, threshold_minutes, offer}`. The command never
writes. With `gaps.note_prompt: off`, `offer` is always null.

## Offer rule

After a gesture's write lands, bob builds **at most one** offer from the
rows that gesture touched, against the post-write ledger at the exact
current minute. Offers exist for today only.

| Gesture | Candidate |
| --- | --- |
| Start (`=`, `=name`, link starts, Obsidian start snippets) | The uncovered stretch that ends at the started row's start: the gap it just settled. Never the head stretch before the day's first session. |
| Unplaced tail record (`x=`, `x=3`, `x=build2 x=fix3`, unplaced `-T/--took` such as `-T 1`, `-T 3`) | The stretch ending at the stack's earliest start |
| Close (`x`, `Nx`, Obsidian Ctrl+Enter) | When the closed row's end is before now: the open tail starting at that end. A close that is on time or early offers nothing. |
| Never | Placed records and fills (`~`, `~n`, `~HHMM`, `~~`, `…+`, placed `-T ...~...` such as `-T 1~`), `+N`/`-N` resizes, `-T 0`, hand edits, `bob gcal sync`, reconcile, `bob snooze wake` |

A candidate survives only if it is at least `gaps.note_prompt` minutes
long and has no attached note. Of the survivors, the one with the latest
end wins. The offer's **key** is `YYYY-MM-DD@HHMM` of the stretch's start.
That key is the same whether the gap is still open or already settled, so
a reset start, or a start after a prompted late close, never asks twice.
Clients remember dismissals in memory, per day, as
`{key: minutes_at_dismissal}`. They re-offer only if the same key comes
back at least one threshold longer. Two clients may each ask once about
the same skipped gap. Plain `bob capture` never prompts; it prints one dim
hint line instead.

The offer JSON is precomputed by bob:

```json
{
  "key": "2026-12-01@1115",
  "date": "2026-12-01",
  "pin": "1115",
  "start": "11:15",
  "end": "13:15",
  "open": false,
  "minutes": 120,
  "fill": "x=~1115",
  "before": {
    "name": "MEET",
    "start": "10:45",
    "end": "11:15",
    "clock": "worked"
  },
  "after": {
    "name": "BUILD",
    "start": "13:15",
    "end": "13:15",
    "clock": "worked",
    "running": true
  },
  "display": {
    "kicker": "GAP · 11:15–13:15 · 2h 00m",
    "prompt": "What filled it?",
    "hint": "◦ gap 11:15–13:15 · 2h 00m · note it: bob gaps note -- <what filled it>"
  }
}
```

Bead `name` and `hue` appear only when known and `running` only when true, so clients treat an absent `running` as false.

For an open tail, `open` is `true`, `after` is `null`, and the kicker
reads `OPEN GAP · since 10:25 · 25m`. `fill` is present only when the pin
resolves to exactly that stretch.

## Following covered notes

> A Gap Note's time is where its stretch starts. When recorded time covers
> the pin, the note moves forward to the first minute of its stretch that
> is still unrecorded. When nothing of its stretch is left, the note is
> spent: kept, shown muted, never deleted. Bob never deletes authored
> prose.

Terms come from the read-time join. A note's **stretch** is its attached
slice: from its pin to the next pin in the same gap, or to the gap's end.
For today's open tail, the stretch ends at now. The first note in a gap
also owns the gap's head. A **real gap** is either a numbered gap of at
least 5 minutes, or today's live open tail.

**Following (write basis: exact).** A Bob writer that knows the day's
ledger before and after its own write uses this rule. Today those writers
are capture and reconcile's settle pass. The rule applies to each note
that was attached before the write and is covered after it:

1. Start at `m = pin`. While some post-write session contains `m`, set
   `m` to that session's end. Chained sessions are walked through in one
   pass.
2. The note moves to `m` when all of these hold:
   - `m` is before the stretch's pre-write end.
   - The slice the note would actually own after the write — from `m`
     to the next session, the next attached pin in the same post-write
     gap or live tail, and the pre-write stretch end — is at least 5
     minutes. The 5-minute floor does not apply only when the note
     continues its original live-edge stretch into the actual post-write
     live tail. A short closed gap is never skipped to reach a later
     one, and a note never moves past its old stretch.
   - The pin has no duplicate row, and the row is in the first `## Gaps`
     section.
3. Otherwise the note is **spent**. It stays covered, and capture keeps
   warning `gap_note_covered` exactly as before.

Stretches are disjoint, so two notes can never follow onto the same
minute. A note never moves backward, and it never moves into time that
was not part of its own stretch.

**Repair (ledger basis: proven from the current ledger alone).** A
covered note with no pre-write slice gets this rule. It covers hand
edits, Obsidian edits, `bob gcal sync` born-done meetings, and existing
covered rows. Let `S` be the session that contains the pin and ends
latest, and let `q = S.end`. The note moves to `q` only when all of these
hold:

1. No session starts strictly inside `(pin, q)`.
2. `q` starts a gap segment or today's live open tail.
3. The destination pin is not taken, and the destination gap holds no
   attached notes anywhere inside it — including a later first pin that
   owns its head and any notes in the live tail.
4. The destination is a real gap: a numbered gap of at least 5 minutes,
   or today's live open tail.
5. No later covered pin inside `S` also qualifies; the latest pin wins.
6. The pin has no duplicate row, and the row is in the first section.

Anything else stays covered and is reported by `bob gaps check`. When
both rules apply to a note, they agree.

| Ledger before | Change | Result |
| --- | --- | --- |
| gap 11:55–13:00, note `1155` | capture READ 11:55–12:10 | `1155 → 1210`, owns 12:10–13:00 · 50m |
| same | `x=build2 x=fix3` placed at 11:55 (11:55–12:20) | `1155 → 1220` |
| same | whole-gap fill 11:55–13:00 | spent; `gap_note_covered` as before |
| same | fill 12:20–12:40 | unchanged; the pin is not covered |
| notes `1155` A, `1230` B | fill 11:55–12:40 | A spent (11:55–12:30 recorded); B `1230 → 1240` |
| notes `1155` A, `1230` B | fill 11:55–12:10 | A `1155 → 1210` (owns to 12:30); B unchanged |
| gap 11:55–13:00, note `1155` | fill 11:55–12:57 | spent (3 minutes left, under the floor) |
| open tail since 12:10, note `1210`, now 12:30 | record 12:10–12:28 | `1210 → 1228`; continues the tail |
| covered `1155` in READ 11:55–12:10, gap 12:10–13:00 unnoted | reconcile repair | `1155 → 1210` (ledger basis) |
| covered `1155` under hand-typed 11:55–12:05 + 12:05–12:20 | reconcile repair | not proven; `check` reports it |
| covered `1155`, gap at 12:10 already noted | reconcile repair | not proven; `check` reports it |

Spent notes are kept, never deleted. Capture follows only what its own
write covered; it never repairs older covered notes. Head alignment is
out of scope: Bob does not snap a mid-gap first pin to the gap's start.
Repair runs only on today's ledger inside `bob task reconcile`. No new
config: following is correctness, so `gaps.note_prompt: off` does not
disable it.

## Capture

A successful real `bob capture` that produces an offer, writes a note,
or follows a note gains a top-level additive `gap_note`:

```
{threshold_minutes, offer: {…} | null, written: {at, text, line} | null, moved: [{from, at, text, line, start, end, minutes, open}]}
```

`moved` is omitted when empty. Dry runs omit the field. A capture that
neither offers, writes, nor moves also omits it, so older goldens stay
byte-identical. When the field is present, both `offer` and `written`
keys are always serialized.

`-g/--gap-note TEXT` stages the note upsert into the same all-or-nothing
capture batch on the offered pin. JSON then reports `written` and
`offer: null`. It refuses `gap_note_unasked` when the batch has no offer,
including `gaps.note_prompt: off`. Writer refusals are
`gap_note_empty`, `gap_note_multiline`, and `gap_note_too_long`.

Capture follows before staging `-g`, so `-g` and the offer engine see
the followed ledger. The follow step runs only when the day file changed,
with the write basis, and writes the move back into the staged day file
so it commits atomically. It reuses the before/after joins that
`gap_note_covered` already computes and reuses the post-write day for
move receipts, so the lane gains no extra day-span work. Each
`moved[].line` names the row in the final committed file, after any
`-g` row sorted above it. After follow and `-g`, capture runs the
empty-bullet planner on that same post-write day span: a start that
settles a gap leaves `- **HHMM**` on disk when the offer is skipped, and
`-g` on that pin transforms the row so no bullet remains. The planner
does not add capture JSON or human output.

Human output prints one dim line per move after the success lines and
before the offer hint: `◦ gap note 11:55 → 12:10 · More procrastinating
and some bathroom time`. In a dry run it prints `◦ would move gap note
…`. A `-g` write prints `◦ noted 09:00 · lunch` instead of the offer
hint.

After following, only spent notes are attached-before and covered-after,
so the existing `gap_note_covered` warning text and code stay unchanged:
`fill 11:15–13:15 covers gap note "lunch" (kept, now covered)`.
`x=~HHMM` never creates a note.

`capture-complete` whole-gap rows (`~HHMM`) append `· ◦ <first note>`
when the stretch has one. The replacement token is unchanged. A
config-load failure skips the suffix and does not fail the picker.

## Conformance vectors

`tests/fixtures/gap_notes/vectors.json` owns four groups with documented,
language-neutral schemas (`schemas` in the fixture file):

- `rows`: parse and diagnostics — section boundaries, CRLF, fences and
  frontmatter, duplicate sections, duplicate pins, too-long rows,
  malformed and indented rows, children subtrees, colon pins, bare-pin
  Empty rows, Note-over-Empty precedence in both orders, and Empty-vs-Empty
  duplicates.
- `write`: upsert and clear plans — section creation on an empty and a
  nonempty note, sorted insert, replacement that keeps children, first-pin
  replacement on duplicates, in-place transform of an Empty bullet (LF and
  CRLF), Note-wins replacement when both hold a pin, clear of an Empty
  row, clear that keeps or drops the section, the three refusals, the
  missing-pin no-op, and CRLF preservation.
- `join` (Rust only): a daily note plus `now` and the noteworthy
  threshold, giving attachments and slices, covered notes, outside
  reasons, needs-note `empty` bullets with their gap geometry,
  `stale_empty` bullets with one reason each, and the noted / noteworthy
  counts. Cases include a fill that splits a gap, a deleted session that
  merges two noted gaps, a later edit that covers a pin, an unbracketed
  open tail, each stale reason, and the 14/15-minute threshold edge.
- `offer` (Rust only): a daily note plus `now`, the offer threshold, and
  the rows a gesture touched (`started`, `tail_recorded`, `closed`),
  giving the offer JSON or `null`. Cases include a start that settles a
  back-gap, a silent head stretch, the 14/15-minute threshold edge, an
  already-noted gap, a late close that offers the open tail, an on-time
  close, an unplaced `x=` stack, latest-end wins, and `off`.

`tests/fixtures/gap_notes/follow_vectors.json` owns three Rust-only groups:

- `move`: `move_pin` reinsertion — sorted moves up and down, children
  kept, CRLF, `missing`, `taken`, and the no-op.
- `follow`: the planner — every worked-example row, plus duplicate pins,
  a row in a duplicate section, a past-day repair, and idempotence.
- `sync`: the empty-bullet planner — no-section create, 14m vs 15m, a
  mid-gap note, a head-fill re-pin, a whole-fill heading drop, children
  surviving, duplicate Empty rows, the live tail never stored, tracking
  off pruning only, idempotence, CRLF, and an off-start re-pin.

Both typed loaders (`vectors.rs`, `follow_vectors.rs`) reject unknown
groups, runners, and modes instead of skipping them. Do not add groups to
the shared `vectors.json`: the JavaScript twin copies that file byte for
byte and its loader may reject unknown groups.

Plugins copy the fixture byte-for-byte into their
`scripts/fixtures/gap_notes/` and run the `rows` and `write` groups
verbatim. The `join`, `offer`, `move`, `follow`, and `sync` groups are Rust-only
until later plugins phases.
