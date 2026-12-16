# Task date marks

This guide is the authoritative display contract for task date-family
marks (canonical task dates plus recurrence rules) and note/log stamp
shorthands, in the style of `docs/freshness.md` §11 and the
`docs/projects.md` "Priority marks" section. The JavaScript mirror is
`api.dateMarks` (namespace v1, top-level api v3) in bob-ledger-tools,
which stays dates-only (a minute is an additive option); its tests run
the conformance vectors below verbatim.

## What you see

Every canonical `created`, `scheduled`, `completion`, and `cancelled`
task date renders as a small monochrome icon plus a calendar label
instead of a `KEY | YYYY-MM-DD` Dataview pill, and every readable
`[repeat:: …]` rule renders as a quiet loop plus a spoken cadence:

```text
before: - [ ] Add ability to install agent CLIs  CREATED│2026-08-31  SCHEDULED│2026-09-04
after:  - [ ] Add ability to install agent CLIs  + Aug 31  ⧗ Sep 4
```

More examples (glyphs approximated in plain text):

```text
- [?] Ship the importer  + yesterday  ⧗ Fri
- [ ] Rename the queue input  + Sep 29  ⧗ today          ← scheduled today reads a touch stronger
- [x] Review the /sase_memory_write skill  + Aug 29  ✓ Sep 3   ← closed tasks rest (faint)
- [-] Old idea  + Mar 2  ⊘ today
- [?] Brush teeth  ⟲ daily  + today  ⧗ tomorrow
- [ ] Pay Kelly salary!  ⟲ monthly · 1st  + Oct 8  ⧗ Nov 1
- [ ] Call the dentist  + 19:15                  ← created today at 19:15
- [x] Call the dentist  + 19:15  ✓ 19:42         ← done 27 minutes later
- [-] Old idea  + Sep 29  ⊘ 08:03
```

A date with a valid [minute companion](task-instants.md) shows the
minute instead of `today`; on any other day it reads exactly as before
(see [Minutes](#minutes)).

Hovering any mark shows the exact date and its distance, for example
`Scheduled Fri, Oct 9 · in 2 days` followed by
`Ctrl+Shift+P to reschedule`. Moving the cursor into a mark, or
clicking it, reveals `[scheduled:: 2026-10-09]` for editing.

A dated note reads `16:39 — text` today and `Dec 8 — text` later,
in Live Preview and Reading view, with the exact datetime on hover
and the stored Markdown unchanged (see [Stamps](#stamps)).

## Principles

Display-only: Tasks dates stay `[key:: YYYY-MM-DD]`, and minutes
live only in the `created_at` / `closed_at` companions that
[Task birth and close minutes](task-instants.md) owns. Date-mark JS
writes nothing, and the Rust, Tasks, and Dataview semantics are
unchanged. Store absolute, show relative: near dates
read as words, and the tooltip always has the exact date. Shape
carries meaning; color whispers: each field has its own silhouette,
ink is monochrome, and emphasis comes from weight and opacity, never
hue. Quiet by default, louder only when it matters: `created` is the
quietest mark, and a scheduled date arriving today is the only
emphasized state. Reversible: the cursor or a click reveals the raw
field, source mode shows raw text, a session toggle restores the
pills, and without bob-ledger-tools the vault looks exactly as it
does today. One glyph definition (CSS masks) shared by every
surface.

## Fields and glyphs

The four glyphs are refined, monochrome versions of the Tasks emoji
already seen in query results (`➕ ⏳ ✅ ❌`). The one deliberate
change is cancelled: `⊘` replaces `×`, because a bare `×` beside the
created `+` reads as a pair of math operators (and as a close
button).

| Stored key   | Tooltip verb | Glyph            | Tasks emoji it replaces |
| ------------ | ------------ | ---------------- | ----------------------- |
| `created`    | `Created`    | plus             | ➕                      |
| `scheduled`  | `Scheduled`  | hourglass        | ⏳                      |
| `completion` | `Done`       | check            | ✅                      |
| `cancelled`  | `Cancelled`  | circle-slash (⊘) | ❌                      |
| `repeat`     | — (not a date; see below) | loop (⟲) | 🔁 (Tasks recurrence) |

`due` and `start` are out of scope: the vault uses `start` for clock
times and `due` only 3 times. Adding one later is a new row here, a
new glyph, and a new key in the repair-flag selector.

Final geometry (viewBox `0 0 16 16`, black stroke,
`stroke-width 1.9`, `stroke-linecap`/`stroke-linejoin` `round`,
`fill none`; used as CSS masks): plus `M8 3.25v9.5 M3.25 8h9.5`;
hourglass `M4 1.9h8 M4 14.1h8` with bulbs
`M5.1 1.9v1.6c0 1.9 1.2 3.1 2.9 4.5c1.7-1.4 2.9-2.6 2.9-4.5V1.9` and
`M5.1 14.1v-1.6c0-1.9 1.2-3.1 2.9-4.5c1.7 1.4 2.9 2.6 2.9 4.5v1.6`;
check `M3.1 8.6l3.1 3.1l6.7-6.9`; circle-slash
`<circle cx="8" cy="8" r="5.9"/>` plus `M3.83 3.83l8.34 8.34`.

## Label grammar

Let `Δ` be whole days from today (local date) to the field's date.

| Δ                           | Label                                       |
| --------------------------- | ------------------------------------------- |
| 0                           | `today`                                     |
| +1                          | `tomorrow`                                  |
| −1                          | `yesterday`                                 |
| +2 … +6                     | short weekday of the date: `Mon` … `Sun`    |
| any other Δ, same year      | `Oct 22` (short month, day without padding) |
| any other Δ, different year | `Oct 22, 2027`                              |

Weekday names are used only for the coming six days: a past weekday
would make `⧗ Mon` ambiguous, so past dates beyond yesterday use
month and day. The weekday rule wins over the year rule (on Dec 30, a
Jan 1 date reads `Fri`). Words are lowercase; month and weekday
names are capitalized fixed English, matching the freshness mark.
One grammar for all four fields makes a closed task read as a small
timeline (`+ Aug 29  ✓ Sep 3`); the task's age stays one hover away.

## Tooltip

The mark carries `role="img"`, `aria-label`, and
`data-tooltip-position="top"`, lines joined with `\n`, never
containing `::`. Line 1 is `{Verb} {short date} · {relative}`,
where `{short date}` is the freshness short date (`Fri, Oct 9`, year
appended across years) and `{relative}` is `today`, `tomorrow`,
`yesterday`, `in N days`, or `N days ago` in exact days. Line 2,
scheduled only, is `Ctrl+Shift+P to reschedule`. Examples:
`Created Tue, Sep 29 · 8 days ago`;
`Scheduled Fri, Oct 9 · in 2 days` + reschedule hint;
`Done Mon, Oct 5 · 2 days ago`;
`Cancelled Tue, Dec 30, 2025 · 281 days ago`.

## Anatomy and tones

A mark is `span.bob-date-mark` with `span.bob-date-mark-glyph` (the
mask) and `span.bob-date-mark-label` (the text), carrying
`data-field`, `data-date`, `data-when` (`past` | `today` |
`future`), and `data-fold-space` (`data-rendered="true"` on
rendered-view marks; `data-time` and `data-lead` on a mark with a
[minute](#minutes), plus `tabindex="0"` on a rendered one). Metrics match `.bob-fresh-mark` exactly
(interface font at 0.8em, `tabular-nums`, weight 550, inline-flex
with a 0.22em gap, pill padding/margin, `vertical-align: 0.05em`);
the glyph box is 1.08em square; hover is opacity 1 plus a 10%
`currentColor` capsule; transitions off under
`prefers-reduced-motion`.

| Situation                                      | Ink                                          | Opacity / weight |
| ---------------------------------------------- | -------------------------------------------- | ---------------- |
| default                                        | `--bob-date-color-{field}`, else `--text-muted` | 0.85          |
| quiet: any `created`; past `scheduled`         | same ink                                     | 0.7              |
| emphasis: `scheduled` with `data-when="today"` | `--bob-date-color-today`, else `--text-normal` | 1, weight 650 |
| resting: inside a closed task (`x`, `X`, `-`)  | `--text-faint`                               | 0.75; wins over every other row |

Resting is derived from the nearest `li.task-list-item[data-task]`
or `.HyperMD-task-line[data-task]` ancestor, exactly like the
priority mark. Theme hooks
`--bob-date-color-{created,scheduled,completion,cancelled,today}`
are unset by default. There is no red and no "overdue" state: a past
scheduled date means the task already resurfaced, not that it is
late.

## Eligibility and folding

For each key: the occurrence gate counts
`/(^|[^A-Za-z0-9_-])key\s*::/gi` and requires exactly one (so
`[rescheduled:: …]` never counts, and duplicates get no mark). The
canonical form is `[key:: YYYY-MM-DD]` or `(key:: YYYY-MM-DD)` with
a matching bracket pair, a lowercase key touching `::`, padding
spaces only, and a strict calendar date. Each key is judged on its
own. Any canonical field outside code gets a mark: task lines,
plain bullets, quotes, continuation lines, paragraphs. Excluded:
source mode and code positions in Live Preview; text under `code`,
`pre`, `.dataview.inline-field`, `.bob-date-mark`,
`.bob-priority-mark`, or `.bob-fresh-mark` in rendered views.

Whitespace-run folding (Live Preview): the decoration starts at the
first space of the U+0020 run directly before the field, and the
widget restores one uniform gap — Tasks-written double-spaced
`completion`/`cancelled` fields sit with the same gap as
single-spaced ones. A field beginning the line's content never
folds. A selection endpoint never sits inside a fold. While a cursor or
selection end lies strictly inside the space run, that field's mark folds nothing
and the spaces show as text; the fold returns once the cursor leaves the run.
Folded spaces still never reveal the field.

## Minutes

A `created`, `completion`, or `cancelled` mark can carry the minute
from its companion: `created_at` for `created`, and `closed_at` for
`completion` or `cancelled`. [Task birth and close minutes](task-instants.md)
owns the storage and decides validity; this section owns only how a
valid companion looks. `scheduled` never gets a minute.

- **Folding.** A valid companion folds into its partner's mark and
  never gets its own chip.
- **Label.** On Δ 0 the label is `HH:MM` instead of `today`, for
  example `+ 19:15`, or `+ 00:00` at midnight (a real minute, never
  "unknown"). Every other Δ keeps the [label grammar](#label-grammar),
  so a companion from yesterday reads `+ yesterday`.
- **Tooltip line 1.** `{Verb} {short date} at HH:MM · {relative}`, on
  every day, for example `Created Wed, Oct 7 at 19:15 · today`.
- **Lead time.** A `completion` or `cancelled` mark adds the line
  `{lead} after it was created` when both minutes are valid and the
  close minute is not before the created minute. `{lead}` counts
  whole minutes: `Nm` below 60 minutes, `Nh` or `Nh Mm` below 24
  hours, and `Nd` or `Nd Hh` from 24 hours on (smaller units are
  dropped). It is wait time, not work time, and it stays
  tooltip-only.
- **`data-time`.** A mark with a valid companion carries
  `data-time="HH:MM"` beside `data-date`.
- **`data-lead`.** A close mark that shows the lead line also carries
  `data-lead` (for example `data-lead="27m"`), so a relabel can rebuild
  the whole tooltip. It never contains `::`.
- **Adjacent companion.** When only U+0020 spaces separate the
  companion from its partner (companion first), one decoration spans
  from the first space before the companion through the partner
  field. Any selection touching the companion, the partner, or the
  spaces between them stops the fold. A cursor strictly inside the
  companion's own leading space run keeps the mark at fold 0, like
  any other field (DT8).
- **Separated companion.** For example the stale-host order
  `[created_at::] [fresh::] [created::]`, or `closed_at` with
  `created_at` / `created` between it and `completion`. The companion
  gets its own hidden, widget-less decoration (folding its own space
  run), and the two decorations are pair-linked: a selection on either
  piece stops both folds. Clicking the partner's mark places the
  cursor in the partner, which stops both.
- **Reveal.** When a pair stops folding, the field under the cursor
  shows its raw text and the other piece shows as Dataview's ordinary
  inline-field pill, which the [repair flag](#repair-flag) skips.
  Moving the cursor onto that pill shows its raw text too.
- **No partner mark.** A companion folds only into a partner mark on
  the same line. When the partner has no mark (for example the
  date-mark gate also counts a second `created` inside inline code,
  which the resolver masks) or sits in code, the companion stays as
  written.
- **Copy.** Copying stays exact: both raw fields, byte for byte. In
  rendered views a hidden companion stays in the DOM (see
  [Rendered views](#rendered-views)), so its bytes stay in
  `textContent` and in a copied selection.
- **Accessibility.** The accessible name is the whole tooltip.
  Inspection works from keyboard and touch, not hover alone. In Live
  Preview the caret or a tap reveals the pair. A rendered minute mark
  (reading view or Tasks results) is focusable (`tabindex="0"`). One
  delegated listener per window opens its tooltip on keyboard focus
  (`focusin`) or a touch tap (`pointerup` with `pointerType` `touch`),
  through Obsidian's `displayTooltip` (else `setTooltip`). It never
  prevents default, so a click on a Tasks-host mark still opens Tasks'
  date editor. Without either function, the focusable mark and its
  `aria-label` remain.
- **Tabular numerals.** `today` and `19:15` are both five
  characters, so the swap causes no layout shift.

An invalid companion never folds. It stays a repair pill (see below),
and its partner shows the plain day.

## Requirement marks

A requirement's [birth minute](task-instants.md#requirements), the one
trailing `[created_at:: YYYY-MM-DDTHH:MM]` a req carries when it was added
after its task's creation session, renders as an exact sibling of the
task's own `+` mark. Today is `2026-12-15`:

```text
- [ ] #task Ship the exporter  + Dec 12
	◇ Handles supported inputs                 ← born with the task: no mark
	◇ Handles CRLF  + yesterday               ← [created_at:: 2026-12-14T09:05]
	◇ Preserves the BOM  + 12:24              ← [created_at:: 2026-12-15T12:24]
```

- **Anatomy.** The same `span.bob-date-mark` as the task's created mark:
  the plus glyph, interface text, `tabular-nums`, the quiet `created`
  tone, and the hover capsule. It carries `data-field="created"`,
  `data-subject="req"`, `data-date`, and `data-time`. The field never
  folds into a partner: a req has no `created` date, so the mark replaces
  the field itself.
- **Label.** The [label grammar](#label-grammar) with the
  [Minutes](#minutes) rule: `+ 12:24` on the day the req was added, then
  `+ yesterday`, then `+ Dec 12`. It relabels at midnight with the
  existing [rollover](#rollover-and-toggle), keeping `data-time`.
- **Tooltip.** Line 1 is `Added {short date} at HH:MM · {relative}`, for
  example `Added Tue, Dec 15 at 12:24 · today`. The verb is _Added_,
  distinct from the task's _Created_. Line 2 appears when the owner task's
  `created_at` is valid and earlier than the req's minute: `{lead} after
  the task`, with the [lead-time](#minutes) units, for example
  `12m after the task`. The tooltip never contains `::`, and it is the
  accessible name, with the same keyboard and touch inspection as a
  minute mark.
- **Resting ink.** The mark follows the row's `[data-bob-req-state]`, so it
  quiets with met, moot, excluded, and dropped rows like the req's text.
  It is never struck through.
- **CLI cards.** Bob's human CLI cards print the same label after the
  req's text, computed from the current Bob day: `◇ 2 Handles CRLF + Dec 18`.
  JSON clients get the minute as `created_at`
  ([Requirement readers](task-instants.md#requirement-readers)).
- **Always shown.** A req mark is never hidden because its label matches
  its owner's or its parent's mark: presence is the signal.
- **Reveal and copy.** Moving the caret onto the mark reveals the raw
  field, and copying is byte-exact. The "Toggle task date marks" command
  governs req marks too. Source mode, and a vault without bob-ledger-tools,
  show a plain Dataview field.
- **Validity.** Only a [valid](task-instants.md#requirement-validity) req
  field renders. An invalid one (malformed, duplicated, misplaced, or
  beside `created` or `closed_at`) stays a raw pill with the
  [repair flag](#repair-flag).
- **Surfaces.** Live Preview reads the exact source line, and the mark
  follows owner and parent edits: changing the owner's minute, or adding
  or removing a `#task` above the req, updates the unchanged req's mark,
  lead, and repair flag at once. Reading view
  reads the row's own source line through section info, with the same
  carrier pattern as [task companions](#rendered-views).

No Bob writer emits a req field before bob-ledger-tools renders it. A host
that does not run that renderer shows a req field as a raw Dataview pill
with the repair flag.

## Repair flag

While marks are on, any leftover
`created`/`scheduled`/`completion`/`cancelled`/`repeat`/`created_at`/`closed_at`
Dataview pill in Live Preview is a field Tasks cannot read (or a
guarded repeat, or an invalid minute companion): a bad date, a word,
a datetime, a duplicate, mismatched brackets, an uppercase key, a
space before `::`, the checklist guard, or a companion that fails
[validity](task-instants.md#validity). CSS flags it with full
opacity and a dashed orange border, matching the freshness and
priority flags. Template placeholders in `_templates` are also
flagged: the flag truthfully says Tasks cannot read the value as a
date.

A Live Preview line whose valid companion folds into its partner's
mark carries the line attribute `data-bob-date-instants`, which names
each folding companion key followed by its partner key, in line
order (for example `closed_at completion created_at created` on
DT3). The flag skips a pill whose key that attribute names on its
own line, because the cursor in one piece of a pair shows the other
piece as an ordinary Dataview pill (see [Minutes](#minutes)). The
pieces of a folding pair are never flagged. Every invalid companion,
and every key the attribute does not name, keeps the flag (DN10–DN17).
A line with no folding companion has no attribute. A valid
[requirement birth minute](#requirement-marks) renders as a req mark and is
never flagged; an invalid one keeps the flag.

## Recurrence (not a date)

A recurrence mark is `span.bob-date-mark[data-field="repeat"]` with
`data-rule` (the rule as written, whitespace-collapsed),
`data-when-done` (`true`/`false`), and `data-fold-space`
(`data-rendered="true"` on rendered views). It contains the usual
`span.bob-date-mark-glyph` + `span.bob-date-mark-label`. It has no
`data-date` and no `data-when`, and keeps `role="img"`,
`aria-label`, and `data-tooltip-position="top"`.

Glyph: a rectangular two-arrow loop, a refined monochrome 🔁. It
deliberately avoids the circular arrow, which already means `⟳ Review`
and due freshness. Geometry (viewBox `0 0 16 16`, black stroke,
`stroke-width 1.8`, round caps and joins): `M2.6 9.4V6.6A2.6 2.6 0 0 1
5.2 4h8.2M11 1.6 13.4 4 11 6.4M13.4 6.6v2.8A2.6 2.6 0 0 1 10.8 12H2.6M5
9.6 2.6 12 5 14.4`. Defined as `--bob-date-glyph-repeat`.

Ink is always the quiet tone: `--bob-date-color-repeat`, else
`--text-muted`, at opacity 0.7 (like `created`). There is no emphasis
state and no hue. Closed rows rest faint via explicit
`li.task-list-item[data-task=x|X|-] .bob-date-mark[data-field="repeat"]`
and `.HyperMD-task-line[...]` rules, because the existing resting
selector requires `[data-when]`.

Validity gate (all must hold, else the native pill stays): exactly one
`/(^|[^A-Za-z0-9_-])repeat\s*::/gi` on the line or text node;
`[repeat:: …]` or `(repeat:: …)` with matching brackets, a lowercase
key touching `::`, and ASCII space padding only; the raw value matches
Tasks' charset `^[a-zA-Z0-9, !]+$` before repeated spaces are collapsed,
and starts with `every` plus a space and more text (case-insensitive);
tabs, non-breaking spaces, and other whitespace are invalid rather than
normalized; code positions are excluded exactly as for dates; and the
checklist guard below does not fire. Known limit: the charset check is necessary but not sufficient —
`every blursday` gets a verbatim label, which is still truthful text.

Checklist guard: no mark when the line is a checklist member
(`checklistKindForText` non-null), the task is open (status not `x`,
`X`, `-`), and the rule lacks `when done`. This mirrors the
`checklist_repeat_not_when_done` lint scope (open members), so the
display never hides what the lint flags. Live Preview reads the whole
line plus `freshnessTaskStatus`; rendered views read the nearest
`li.task-list-item` ancestor's own `a.tag` anchors (skipping nested
lists and code) and its `data-task`, lazily and only for text that
contains a repeat source.

Label grammar ("say it the way a person would"): normalize by
trimming, collapsing whitespace, and stripping a trailing `when done`
(case-insensitive). Labels are lowercase except weekday and month
names, use `·` (U+00B7 with spaces) between cadence and detail, and
are never truncated. `day`/`weekday` → `daily`/`weekdays`;
`week`/`month`/`year` (or `1 week` etc.) → `weekly`/`monthly`/`yearly`;
`N days`/`weeks`/`months`/`years` (N ≥ 2) → `every N days` (and so on);
`<Weekday>` or `week on <Weekday>` → `Mondays`; `week on <Weekday
list>` → `weekly · Tue, Fri`; `N weeks on <Weekday list>` (N ≥ 2) →
`every N weeks · Fri`; `month on the <ordinal>`/`last`/`last
<Weekday>`/`<ordinal> <Weekday>` → `monthly · 1st`/`monthly ·
last`/`monthly · last Fri`/`monthly · 2nd Wed`; `N months on the
<ordinal>[ <Weekday>]` (N ≥ 2) → `every N months · 1st`; `<Month> on
the <ordinal>` → `yearly · Jan 15`; anything else stays verbatim
(collapsed, minus `when done`). Ordinals keep their written token,
lowercased. The grammar covers every rule in the vault today.

Tooltip: two lines, never containing `::`. Line 1 is `Repeats <rule as
written, collapsed>`; line 2 is `Next date counts from completion`
when `whenDone`, else `Next date follows the schedule`.
`relabelRenderedDateMarks` already skips repeat marks because
`dateMarkModel` returns `null` for `repeat`. `api.dateMarks` v1 stays
dates-only: `fields` is unchanged and `model("repeat", …)` is `null`.
The blocked-reason `repeat` checkbox shares this loop mask, so the
checkbox loop matches the `⟲ daily` mark on the same line
(`docs/blocked-marks.md`).

## Stamps

A dated note (or task log row) leads with an italic stamp
`*YYYY-MM-DD HH:MM* — body`, or `*STAMP · 🤖 NAME* — body` for an
agent-signed note. Obsidian shows the stamp as a shorthand; the
stored bytes never change. Task log rows shorten too, including
Schedule dates (`06:55 · Dec 11 → Thu`).

**Today shows the time. Any other day shows the day.**

| Stamp | Shown on Dec 13, 2026 |
| --- | --- |
| `2026-12-13 16:39` | `16:39` |
| `2026-12-12 22:10` | `yesterday` |
| `2026-12-08 20:22` | `Dec 8` |
| `2025-07-07 00:00` | `Jul 7, 2025` |
| `2026-12-13 00:00` | `today` |
| `2026-12-13 15:02 · 🤖 athena.foo` | `15:02 · 🤖 athena.foo` |
| `2026-12-13 06:55 · 2026-12-11 → 2026-12-17` (Schedule Log) | `06:55 · Dec 11 → Thu` |

- The day uses the [label grammar](#label-grammar), so a note's
  `yesterday` and the task's `+ yesterday` always agree. A bare
  24-hour time already means today on snooze marks.
- `00:00` means "no time given": Bob writes it when a note is
  backdated to a day, so it shows as a day and never as a clock time.
  A task's `created_at` / `closed_at` companion is the opposite:
  `T00:00` is real midnight and shows as `00:00`, because an unknown
  minute is simply an absent companion.
- A plain note filed in the exact minute its task's `created_at`
  records has no stamp at all: the task's `+ 19:15` already says when
  it was written. Any other minute, a task without a valid
  `created_at`, a backdate, or an agent signer keeps the stamp (see
  [the birth minute](capture.md#a-note-in-its-tasks-birth-minute)).
- The tooltip is `{short date}[ at HH:MM] · {relative}`, using the
  freshness short date and `dateMarkRelativePhrase`. It has no verb,
  because a backdated stamp is not when the note was written. Example:
  `Tue, Dec 8 at 20:22 · 5 days ago`; for `00:00` the time is left
  out: `Mon, Jul 7, 2025 · 524 days ago`.
- Look: the whole lead is upright, slightly smaller (`0.88em`), and
  muted with tabular numbers; its dash is faint and an agent's name
  quiets with it. There is no icon: the row already has a marker, and
  position says what the label is.
- Eligibility: a lead is one italic span at the very start of a list
  item, then `—`, then a nonblank body. `*…*` and `_…_` both match
  (Prettier writes underscores; Reading view cannot tell them apart).
  The inside is exactly one of `STAMP`, `STAMP · 🤖 NAME`, `DATE`,
  `STAMP · DATE`, `STAMP · DATE → DATE`, or `DATE → DATE`. One
  invalid date rejects the whole lead.
- Caret rule: the shorthand stays while typing in the note. Moving
  the cursor onto the stamp (or clicking it) shows the full source
  text.
- Copying is exact: copying from either view gives the full
  datetime, because `16:39` in another document would be meaningless
  tomorrow.
- Vectors: `ST` (note stamps), `SL` (Schedule/task-log shapes), `SN`
  (rejected leads), `SC` (caret), and `SR` (rollover) below.

Display-only: no Markdown changes, and no writer, parser, or Rust
code changes. `api.dateMarks` v1 does not change: `fields` stays the
same four, and `model("stamp", …)` is `null`.

## Surfaces and interaction

Live Preview uses a `Prec.highest` ViewPlugin emitting one
`Decoration.replace` per eligible field, in line order. The mark
hides while any selection overlaps its own field span, so editing
`created` never reveals `scheduled`. A selection endpoint never sits
inside a fold: a cursor resting in the folded spaces unfolds that
field's mark to fold 0. Mousedown places the cursor at
the field start and focuses the editor; it never writes. Widget
equality includes the label, `when`, and tooltip, so a new day
always re-renders. Rebuilds happen on doc, viewport, or selection
changes, Live Preview or file switches, and the `dateMarksRefresh`
effect. Stamps join the same extension, toggle, refresh effect,
and rollover; they add no new extension, command, or setting. The
rendered-view post-processor (sort order 50, before Dataview's pass
at 100) splits each matching text node into
text / mark / text / mark / … for every eligible field, covering
reading view, embeds, hover previews, Dataview `TASK` views, and
Tasks descriptions with a non-trailing field. A duplicate split
across separate text nodes is not detected (the accepted priority
limit). Stamp marks wrap the datetime tokens, the lead, and the
dash without changing any text (see [Stamps](#stamps)).

### Rendered views

A rendered view cannot fold a companion into its partner, so the
same order-50 pass wraps a companion's exact raw text, plus the
U+0020 run directly before it, in a carrier:
`span.bob-date-instant[data-key][data-minute]`. Dataview re-scans
each rendered block's `innerHTML` for inline fields after this pass,
so no attribute holds `::`, and the carrier puts the second colon of
each `::` in its own `span.bob-date-instant-sep` child. The carrier's
HTML therefore never holds `::` and Dataview never turns it into a
pill, while its `textContent` keeps the exact bytes. A carrier is
visible, as the companion's raw text, until it is confirmed:
`data-valid="true"` and `aria-hidden="true"`, set only once the
resolver reports its key valid with the same minute, because the
partner mark's `aria-label` already names that minute. While marks are
on, CSS hides a confirmed carrier with the clip pattern rather than
`display: none`, so its bytes stay in a copied selection and the
hidden companion leaves a single gap. With marks off every carrier
shows its raw text again. Dataview may still rebuild a carrier from
that HTML, so carriers are found by querying the DOM when they are
needed, never through stored references.

Which text gets a carrier depends on where it sits:

- **Reading-view task row** (`li.task-list-item[data-task]`, not a
  Tasks row) whose own text matches `/_at\s*::/i`. The row's exact
  source line is resolved lazily, at most once per row per pass:
  `ctx.getSectionInfo(li)`, the row's `data-line`, then the check that
  the source checkbox matches `data-task`, as task requirements do.
  Each companion that is valid on that line with the same minute gets
  a confirmed carrier, and the partner's mark in that row gets the
  minute (and lead). No section info or a status mismatch writes no
  minute: the companion is left alone (Dataview pills it, as before)
  and the partner shows the plain day. Dataview `TASK` views and
  embeds without section info degrade this way.
- **Tasks row, or a still-detached render outside any list item.**
  Tasks renders a description before the description joins its row, so
  every companion that matches the grammar gets an unconfirmed carrier.
  The Tasks frame pass confirms it (see
  [Tasks query results](#tasks-query-results)). A detached render that
  never joins a Tasks row is never confirmed, so it stays visible as
  raw text.
- **Anywhere else** (a plain bullet, or connected text outside a
  list): nothing changes, so Dataview pills the companion as before.

In reading view the Tasks plugin re-renders each `#task` row with its
own row renderer (`li.plugin-tasks-list-item` with full-mode date
components), so those rows follow the Tasks rule. The section-info
path covers the task rows Tasks leaves alone. A row or text without a
companion-gate match never reaches the resolver.

## Tasks query results

Tasks 8.4.0 always renders query-result date components with its
emoji serializer: `span.task-created|task-scheduled|task-done|task-cancelled`
wrapping an inner `span` whose text is `" ⏳ 2026-10-09"` (full mode)
or `" ⏳"` (short mode). The DOM contract, confirmed against the
installed `obsidian-tasks-plugin/main.js` (`renderTaskLine`,
`taskToHtml`, `tasks-layout-short-mode`):

- Each date component is a direct child span of
  `li.plugin-tasks-list-item > .tasks-list-text`, with its text in a
  single inner span. `done` maps to `task-done`.
- The li receives `data-task` only at the end of `renderTaskLine`,
  so it is the completion signal.
- Short-mode containers carry `tasks-layout-short-mode`.
- Date spans keep Tasks' click (date editor) and contextmenu
  (postpone) listeners.

CSS cannot split the emoji from the date, so unlike the priority
mark (whose Tasks host is CSS-only), full mode needs a small, narrow
JS frame pass — the narrowest JS that degrades to Tasks' native
rendering. `scheduleTasksResultDateMarks(el)` runs at the end of
`renderDateMarksIn`: Tasks renders every description through
`MarkdownRenderer.render`, so it fires once per result row. It queues
`el` when `el` has a result-row ancestor or is still detached, keeps
at most one pending frame (`requestAnimationFrame`, falling back to
a 16ms timeout), and schedules nothing when marks are off or for a
connected non-Tasks element. `runTasksResultDateMarkFrame` resolves
each entry to its row — a still-detached element is retried for up
to 3 frames, a row without `data-task` for up to 60 — deduplicates
rows with a WeakSet, and decorates complete rows with
`decorateTasksResultDates(li, today)`. Exhausted entries are dropped
silently, leaving Tasks' native emoji dates; in the common case the
pass lands before the next paint, so the emoji dates never flash.
Each `task-created`, `task-scheduled`, `task-done`, and
`task-cancelled` span without `data-bob-date-mark` whose inner text
ends in a canonical ISO date gets the same mark
(`foldSpace: true`, `rendered: true`, `data-host="tasks"`) appended
inside the span, which is then flagged `data-bob-date-mark="true"`;
short-mode spans (no date), invalid dates, `task-due`, and
`task-start` are untouched. The pass is idempotent, clicking a mark
still opens Tasks' own date editor (the click bubbles to Tasks'
span), and right-click postpone still works. `relabelRenderedDateMarks`
already covers Tasks-host marks through `data-rendered="true"`, so
they roll over at midnight like every other rendered mark. In short
mode (`rotten.md`, `crowded.md`), CSS alone turns each date span
into a 1.08em glyph box drawing the shared field mask at the default
ink, resting from the row's `data-task`.

Minute companions are not Tasks fields, so Tasks renders them inside
`.task-description`, where the order-50 pass wraps each one in an
unconfirmed [carrier](#rendered-views). Before it builds a complete
row's marks, `decorateTasksResultDates` judges the row with the one
resolver. A row without a carrier skips this step and never reaches
the resolver. Otherwise it synthesizes the row's line from the DOM as
`- [S] #task <description source> <suffix>`:

- `S` is the row's `data-task`, or a space when that is empty.
- The description source walks `.task-description`. Text nodes are
  copied verbatim. A carrier gives `[key:: minute]` from its
  attributes. A date mark gives `[field:: date]`, and a repeat mark
  `[repeat:: rule]`. A fresh mark (which folds `fresh`, `refresh`, and
  `keeps`) gives the run-key placeholder `[fresh:: mark]`, and a
  priority mark gives `[priority:: value]`. A Dataview pill gives
  `[key:: value]` (or `(key:: value)`), and inline code gives a
  backtick-fenced span that the resolver masks. Any other element gives
  its text, and nested lists are skipped.
- The suffix comes from the row's own date components. A full-mode
  inner ISO date gives `[created:: D]`, `[scheduled:: D]`,
  `[completion:: D]`, or `[cancelled:: D]`. `.task-recurring` gives
  `[repeat:: every day]`: only its presence matters.

For each companion that is valid on that line
([validity](task-instants.md#validity)) and whose partner component
exists, the pass confirms its carrier. It also builds the matching
`.task-created`, `.task-done`, or `.task-cancelled` mark with the
minute (label, `aria-label`, `data-time`, and `data-lead`, as in
[Minutes](#minutes)) in the same idempotent pass. Tasks' own spans keep
their click and postpone handlers. An invalid companion's carrier
stays unconfirmed and shows the companion's raw text, and its date
mark shows the plain day.

Short mode stays glyph-only. A short-mode component has no date, so
the partner date comes from Tasks' relative attribute on that
component (`data-task-created`, `data-task-done`, or
`data-task-cancelled`: `today`, `past-Nd` or `future-Nd` with N ≤ 7,
or `past-far` / `future-far`). The companion is accepted iff the bucket
computed from its own date against today equals that attribute, so
`*-far` accepts any date more than seven days away on that side. An
accepted companion's carrier hides, and the glyph never shows a
minute.

Known limit: a query that hides the partner component (for example
`hide created date`) leaves the companion's carrier visible, because
the row then has no partner to fold into. The same holds in short mode
when the bucket differs.

Recurring Tasks results use `span.task-recurring` as a fifth Tasks
host. In full mode the frame pass strips the leading `🔁` (with an
optional variation selector), validates the remaining rule with the
shared recurrence grammar, and appends the same loop mark used
elsewhere. The mark carries `data-host="tasks"`; the native inner span
is clipped while Tasks keeps its event listeners. Unknown shapes,
invalid rules, and open PRE/POST checklist members whose rule lacks
`when done` keep the native rule visible. Checklist membership comes
only from the row's `.task-description` tag pills, and the guard applies
only to open rows. In short mode, CSS replaces the recurring component
with the shared loop mask and rests it faintly for closed rows. With
date marks off, the existing Tasks-host cover hides stale marks until
Tasks redraws.

## Rollover and toggle

The existing minute interval calls
`refreshDateMarksForRollover(now)`: when the local date changed, it
dispatches `dateMarksRefresh` to every markdown editor and relabels
every `.bob-date-mark[data-rendered="true"]` in place (label,
`aria-label`, `data-when`; stamps also relabel `data-label`). A mark
with a minute relabels from `data-date` plus `data-time` and
`data-lead`, so `+ 19:15` becomes `+ yesterday` in place, keeps
`data-time`, and a close mark keeps its lead line. Tasks-host minute
marks relabel the same way. Carriers never change at midnight. Live
Preview widget DOM is never edited in place. The command "Toggle
task date marks" (id `toggle-date-marks`) is session-only and on by
default, and it also covers stamps: it flips
`body.bob-date-marks` (which also gates the repair flag and all
stamp CSS), dispatches
the refresh effect, triggers the Tasks re-render event, and shows
`Date marks on` / `Date marks off`. When off, JS creates no marks
and no carriers, and every existing carrier shows its text again:
a Tasks-result frame that runs after toggle-off drops its queue
without writing, and `onunload` disables marks and clears the
Tasks queue/pending/dedup state so late callbacks cannot decorate
after unload. Re-enabling decorates new rows normally.

## `api.dateMarks` v1

Frozen and additive (top-level api stays v3):
`{ version: 1, fields: ["created", "scheduled", "completion",
"cancelled"], model(field, dateText), render(host, field, dateText,
options) }`. Both are synchronous and never throw. `render` appends
to `host` and returns the element, or `null` for an unknown field or
a non-canonical date. `options.decorative` renders `aria-hidden`
with no tooltip; `options.inheritColor` makes the ink
`currentColor`. `model("stamp", …)` is `null` and `fields` never
grows a stamp entry. Minutes are additive: `model(field, dateText,
options)` takes an optional third argument, and both `model` and
`render` accept `options.time: "HH:MM"`, which applies the
[Minutes](#minutes) label, tooltip, and `data-time`. A
non-canonical `time` is ignored (the plain day renders). `fields`
is unchanged. Nothing consumes the namespace yet; it exists
so a later Task Card or notice can show `⧗ Fri` with the same glyph.

## Rejected alternatives

Changing storage to Tasks emoji or relative text breaks the Tasks
Dataview format and Dataview's field index, rewrites thousands of
vault fields plus the bob-cli parsers and writers, and relative text
rots overnight. A CSS-only restyle of the Dataview pill cannot read
the value, so the ISO date would stay with no `today`/`Fri` and no
repair semantics. A CSS-only restyle of Tasks query results was
rejected for the same reason in full mode — CSS cannot split Tasks'
emoji from its date — while a global MutationObserver over Tasks'
DOM was rejected as wider than needed: the description
post-processor already fires once per result row, so one bounded
frame pass that degrades to Tasks' native emoji dates is enough, and
short mode stays CSS-only. An age voice for created (`5w`) adds a second
grammar and breaks the closed-task timeline. Weekday names for past
dates are ambiguous for scheduled. `×` for cancelled reads as math
next to `+` and as a close button. Per-field hues clash with the
status colors, and a past scheduled date is not overdue. Hiding
created on closed tasks drops data; the resting tone quiets it
instead. One lifecycle chip per task loses per-field reveal. Click
never opens a card or picker: display surfaces never act. `due` and
`start` are out of scope (see above). For stamps: a time on every
day (`yesterday 22:10`, `Dec 8 20:22`) stays nearly as long as the
original; past weekdays (`Tue`) are ambiguous because `Tue` means
next Tuesday elsewhere; ages (`3h`, `5d`) add a second vocabulary
and change while you read; the 0.8em bold date-mark look reads as a
badge at the start of a sentence; replacing text in Reading view
breaks the freshness tooltip and copying.

Non-goals: storage and parser changes from date-mark JS (it still
writes nothing; minute storage belongs to
[Task birth and close minutes](task-instants.md)), Rust CLI/TUI,
`bob query`, Bob Mac Capture output; Task Card, notice, and picker rows (the api enables
them later); Tasks group headings; project-note frontmatter
properties; memory notes.

## Conformance vectors

Today is `2026-10-07` (Wednesday) unless noted. ⏎ separates tooltip
lines. `fold N` is `foldLength` in Live Preview.

| #    | Input                                                                                          | Expected                                                                                                         |
| ---- | ---------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| DM1  | `- [ ] #task Buy milk [created:: 2026-10-07]`                                                  | created · `today` · when `today` · `Created Wed, Oct 7 · today` · fold 1 · quiet tone                            |
| DM2  | `- [ ] #task Call mom [created::2026-10-06] ^call`                                             | created · `yesterday` · `Created Tue, Oct 6 · yesterday`                                                         |
| DM3  | `- [?] #task Ship [scheduled:: 2026-10-08]`                                                    | scheduled · `tomorrow` · `Scheduled Thu, Oct 8 · tomorrow⏎Ctrl+Shift+P to reschedule`                            |
| DM4  | `[scheduled:: 2026-10-09]`                                                                     | `Fri` · `Scheduled Fri, Oct 9 · in 2 days⏎Ctrl+Shift+P to reschedule`                                            |
| DM5  | `[scheduled:: 2026-10-13]`                                                                     | `Tue` (Δ 6) · `Scheduled Tue, Oct 13 · in 6 days⏎…`                                                              |
| DM6  | `[scheduled:: 2026-10-14]`                                                                     | `Oct 14` (Δ 7) · `Scheduled Wed, Oct 14 · in 7 days⏎…`                                                           |
| DM7  | `- [ ] #task Rename [scheduled:: 2026-10-07]`                                                  | `today` · when `today` (emphasis tone) · `Scheduled Wed, Oct 7 · today⏎…`                                        |
| DM8  | `- [ ] #task Install [scheduled:: 2026-09-04]`                                                 | `Sep 4` · when `past` (quiet tone) · `Scheduled Fri, Sep 4 · 33 days ago⏎…`                                      |
| DM9  | `- [x] #task Report [completion:: 2026-10-05]`                                                 | completion · `Oct 5` (never a past weekday) · `Done Mon, Oct 5 · 2 days ago` · resting (CSS)                     |
| DM10 | `- [-] #task Old [cancelled:: 2025-12-30]`                                                     | cancelled · `Dec 30, 2025` · `Cancelled Tue, Dec 30, 2025 · 281 days ago`                                        |
| DM11 | `[scheduled:: 2027-01-02]`                                                                     | `Jan 2, 2027` · `Scheduled Sat, Jan 2, 2027 · in 87 days⏎…`                                                      |
| DM12 | today `2026-12-30`, `[scheduled:: 2027-01-01]`                                                 | `Fri` (Δ 2 across the year) · `Scheduled Fri, Jan 1, 2027 · in 2 days⏎…`                                         |
| DM13 | `- [x] #task Review skill [created:: 2026-08-29]  [completion:: 2026-09-03] ^review`           | two marks in order: created `Aug 29` fold 1; completion `Sep 3` fold 2                                           |
| DM14 | `- [ ] #task A [fresh:: 2026-10-05] [created::2026-09-29] [scheduled:: 2026-10-09]`            | created `Sep 29`, scheduled `Fri`; both ranges disjoint from the fresh mark's range                              |
| DM15 | `- [ ] #task B (scheduled:: 2026-10-09)`                                                       | `Fri`                                                                                                            |
| DM16 | `- [x] #task C [ completion:: 2026-10-07 ]`                                                    | `today`                                                                                                          |
| DM17 | `- Idea for later [created::2026-07-03]`                                                       | created `Jul 3` (plain bullet)                                                                                   |
| DM18 | `> - [ ] #task Quoted [created:: 2026-10-01]`                                                  | `Oct 1` · fold 1                                                                                                 |
| DM19 | `- [ ] #task D x[created:: 2026-10-01]`                                                        | `Oct 1` · fold 0                                                                                                 |
| DM20 | `- [created:: 2026-10-01] starts the bullet`                                                   | `Oct 1` · fold 0 (the field begins the content)                                                                  |
| DM21 | `Paragraph text [scheduled:: 2026-10-09]`                                                      | `Fri` (non-list line)                                                                                            |
| DM22 | ``- [ ] #task E `[created:: 2026-10-01]` ``                                                    | untouched (code)                                                                                                 |
| DM23 | `- [ ] #task G [rescheduled:: 2026-10-09] [scheduled:: 2026-10-10]`                            | scheduled `Sat`; `rescheduled` untouched and not counted as a duplicate                                          |
| DM24 | `- [ ] #task  [created:: 2026-10-07]`, cursor 12 (between the two spaces)                        | created `today`; cursor in the run unfolds to fold 0 (`[13, 35)`); cursor 11 keeps fold 2; after typing `b` (cursor 13) fold 1 |
| DM25 | `- [x] #task Review skill [created:: 2026-08-29]  [completion:: 2026-09-03] ^review`, cursor 48   | completion fold 0 (`[49, 74)`); created stays fold 1 (`[24, 47)`)                                                 |
| DT1  | `- [ ] #task Buy milk [created_at:: 2026-10-07T19:15] [created:: 2026-10-07]` | created · `19:15` · `data-time="19:15"` · `Created Wed, Oct 7 at 19:15 · today` · one decoration from the space before `[created_at::` through `[created::…]` (fold 1) |
| DT2  | `- [ ] #task Call mom [created_at:: 2026-10-06T09:12] [created::2026-10-06] ^call` | created · `yesterday` · `Created Tue, Oct 6 at 09:12 · yesterday` |
| DT3  | `- [x] #task Call the dentist [closed_at:: 2026-10-07T19:42] [created_at:: 2026-10-07T19:15] [created::2026-10-07] [completion:: 2026-10-07]` | created `19:15` (one decoration over `created_at` and `created`); completion `19:42` · `Done Wed, Oct 7 at 19:42 · today⏎27m after it was created`; `closed_at` is hidden by its own decoration and pair-linked with completion |
| DT4  | `- [-] #task Old idea [closed_at:: 2026-10-07T08:03] [created::2026-09-29] [cancelled:: 2026-10-07]` | cancelled `08:03` · `Cancelled Wed, Oct 7 at 08:03 · today` (no lead line: no created minute); created `Sep 29`; `closed_at` hidden and pair-linked |
| DT5  | `- [ ] #task Night shift [created_at:: 2026-10-07T00:00] [created::2026-10-07]` | created `00:00` (real midnight, never `today`) · `Created Wed, Oct 7 at 00:00 · today` |
| DT6  | `- [ ] #task Call [created_at:: 2026-10-07T09:30] [fresh:: 2026-10-07] [created::2026-10-07]` (stale-host order) | created `09:30`; `created_at` folds separately and is pair-linked; the fresh mark is unaffected; a caret on either piece stops both folds: the field under the caret shows its raw text and the other piece an unflagged Dataview pill |
| DT7  | `- [x] #task Report [closed_at:: 2026-10-07T10:05] [created_at:: 2026-10-05T08:00] [created::2026-10-05] [completion:: 2026-10-07]` | completion `10:05` · `Done Wed, Oct 7 at 10:05 · today⏎2d 2h after it was created`; created `Oct 5` · `Created Mon, Oct 5 at 08:00 · 2 days ago` |
| DT8  | `- [ ] #task Buy milk   [created_at:: 2026-10-07T19:15] [created:: 2026-10-07]`, cursor 21 or 22 (inside the companion's leading space run) | created `19:15` stays; fold 0, so the decoration starts at `[created_at::` (`[23, 77)`); cursor 20 or no cursor keeps fold 3 (`[20, 77)`) |
| DT9  | DT1 with a cursor anywhere from `[created_at::` through the end of `[created::…]`, including the space between them | no decoration; the line keeps `data-bob-date-instants="created_at created"` |
| DT10 | DT3 with a cursor in `closed_at` or in `completion` | `closed_at` and completion stop folding together; created stays `19:15`; the line attribute is `closed_at completion created_at created` |
| DT11 | `- [ ] #task [created:: 2026-10-07] Buy [created_at:: 2026-10-07T09:00] [scheduled:: 2026-10-09]` (partner before its companion) | created `09:00`; `created_at` hides separately and is pair-linked; scheduled `Fri` |
| DN1  | `[scheduled:: 2026-13-01]`                                                                     | no mark (repair pill)                                                                                            |
| DN2  | `[scheduled:: tomorrow]`                                                                       | no mark (repair pill)                                                                                            |
| DN3  | `- [ ] #task F [scheduled:: 2026-09-10] (scheduled:: 2026-09-11)`                              | no mark on either (repair pills)                                                                                 |
| DN4  | `[Created:: 2026-10-01]`                                                                       | no mark (key case)                                                                                               |
| DN5  | `[created:: 2026-10-01)`                                                                       | no mark (mismatched brackets)                                                                                    |
| DN6  | `[created :: 2026-10-01]`                                                                      | no mark (key must touch `::`)                                                                                    |
| DN7  | `[created:: 2026-10-01T09:30]`                                                                 | no mark                                                                                                          |
| DN8  | `[due:: 2026-10-09]` / `[start::1700]`                                                         | untouched, and never repair-flagged                                                                              |
| DN9  | `- [ ] #task H [scheduled:: 2026-13-01] [created:: 2026-10-01]`                                | created `Oct 1` still marks; scheduled is a repair pill                                                          |
| DN10 | `- [ ] #task A [created_at:: 2026-10-06T19:15] [created::2026-10-07]` | created `today` (plain day); `created_at` is a repair pill (date mismatch) |
| DN11 | `- [ ] #task A [created_at:: 2026-10-07T09:00] [created_at:: 2026-10-07T09:30] [created::2026-10-07]` | created `today`; both `created_at` fields are repair pills (duplicate) |
| DN12 | `- [ ] #task A [closed_at:: 2026-10-07T10:00] [created::2026-10-01]` | created `Oct 1`; `closed_at` is a repair pill (open line) |
| DN13 | `- [ ] #task Water [created_at:: 2026-10-07T09:00] [repeat:: every day] [created::2026-10-07]` | created `today`, repeat `daily`; `created_at` is a repair pill (recurring line) |
| DN14 | `[created_at:: 2026-10-07 19:15]`, `[created_at:: 2026-10-07T19:15:05]`, or `[created_at:: 2026-10-07T7:15]` before `[created::2026-10-07]` on a task line | created `today`; the companion is a repair pill (malformed) |
| DN15 | `- [ ] #task A [created::2026-10-07] [created_at:: 2026-10-07T19:15]` | created `today`; `created_at` is a repair pill (inside the Tasks suffix) |
| DN16 | ``- [ ] #task A `[created:: 2026-10-01]` [created_at:: 2026-10-07T09:00] [created::2026-10-07]`` | no created mark (the date-mark gate counts the code occurrence); `created_at` stays as written; no line attribute, so both pills keep the repair flag |
| DN17 | `- [ ] #task A [closed_at:: 2026-10-07T10:00] [created_at:: 2026-10-07T09:00] [created::2026-10-07]` | created `09:00`; `closed_at` is a repair pill (open line); the line attribute is `created_at created` only |
| RO1  | a rendered `Fri` mark (date `2026-10-09`) when the day becomes `2026-10-08`, then `2026-10-09` | relabels in place to `tomorrow`, then `today` (`data-when="today"`); Live Preview editors get the refresh effect |
| RO3  | a rendered DT1 mark when the day becomes `2026-10-08` | relabels in place to `yesterday`, tooltip `Created Wed, Oct 7 at 19:15 · yesterday`; `data-time="19:15"` stays |
| RO4  | a rendered DT3 done mark when the day becomes `2026-10-08` | `yesterday`, tooltip `Done Wed, Oct 7 at 19:42 · yesterday⏎27m after it was created`; `data-lead="27m"` stays |
| RO5  | the T10 Tasks-host mark when the day becomes `2026-10-08` | `yesterday`, tooltip `Created Wed, Oct 7 at 19:15 · yesterday`; `data-time` and `data-host="tasks"` stay |
| AX1  | `focusin` on a rendered minute mark, or `pointerup` with `pointerType` `touch` on its label | `displayTooltip(mark, aria-label, {placement: "top"})` (else `setTooltip`); default is never prevented; a mouse `pointerup`, a mark without `data-time`, a Live Preview widget, or marks off show nothing |
| T1   | a complete li (`data-task=""`) with `span.task-scheduled > span` text `" ⏳ 2026-10-09"` | a `Fri` mark appended inside the span, which gets `data-bob-date-mark="true"` |
| T2   | `span.task-done > span` text `" ✅ 2026-10-05"` | a completion mark `Oct 5` |
| T3   | short-mode `span.task-created > span` text `" ➕"` | JS leaves it untouched |
| T4   | an li without `data-task` | retried each frame, decorated once the attribute appears, left untouched after 60 frames |
| T5   | a second pass | adds nothing |
| T6   | `span.task-due` and `span.task-start` | untouched |
| T7   | `" ⏳ 2026-13-01"` | untouched |
| T8   | marks off; a non-Tasks connected `el` | nothing is scheduled |
| T9   | a Tasks-host `Fri` mark on rollover | relabels to `tomorrow` |
| T10  | complete li whose `.task-description` holds `[created_at:: 2026-10-07T19:15]` and whose `span.task-created > span` text is `" ➕ 2026-10-07"` | the companion is hidden in a carrier span; the `.task-created` mark reads `19:15` with `data-time="19:15"`; clicking it still opens Tasks' date editor |
| T11  | T10 in short mode | the carrier is still hidden; `.task-created` stays glyph-only |
| T12  | T10 with `[created_at:: 2026-10-06T19:15]` (mismatch) | no confirmed carrier: the companion's carrier stays unconfirmed and visible; the `.task-created` mark reads `today` |
| T13  | T11 with `[created_at:: 2026-10-06T19:15]` and `data-task-created="today"` (bucket mismatch); then `[created_at:: 2026-09-01T08:00]` with `data-task-created="past-far"` | the carrier stays visible; then the carrier hides (`past-far` accepts any date beyond seven days back) |
| T14  | T10 with no `.task-created` component (a query hides it) | the carrier stays visible (known limit) |
| T15  | `data-task="x"`, description `… [closed_at:: 2026-10-07T19:42] [created_at:: 2026-10-07T19:15]`, components `" ➕ 2026-10-07"` and `" ✅ 2026-10-07"` | both carriers hide; created `19:15`; done `19:42` with `data-lead="27m"` and `Done Wed, Oct 7 at 19:42 · today⏎27m after it was created` |
| T16  | description `… [created_at:: 2026-10-07T09:30]` followed by a fresh mark, component `" ➕ 2026-10-07"` (stale-host order) | the carrier hides; created `09:30` |
| T17  | open row with `" 🔁 every day"` and `[created_at:: 2026-10-07T09:00]`; closed (`x`) recurring row with `[closed_at:: 2026-10-07T10:00]` and `" ✅ 2026-10-07"` | `created_at` stays visible and created reads `today`; `closed_at` hides and done reads `10:00` |
| T18  | open row with `[closed_at:: 2026-10-07T10:00]` | the carrier stays visible |
| RV1  | reading view: DT1 in `li.task-list-item[data-task=""]` whose `ctx.getSectionInfo` maps `data-line` to the DT1 source line | a confirmed carrier whose `textContent` is ` [created_at:: 2026-10-07T19:15]` and whose HTML holds no `::`; created `19:15` with `data-time="19:15"` and `tabindex="0"`; a second pass adds nothing |
| RV2  | RV1 with no section info, a `data-line` past the section, or `data-task="x"` against the `[ ]` source; a plain bullet or a connected paragraph holding a companion | no carrier; the companion text is untouched; created `today` with no `data-time` |
| RV3  | reading view: DT3 in a `data-task="x"` row | both carriers hide; created `19:15`; done `19:42` with the lead line |
| RT1  | complete li with `span.task-recurring > span` text `" 🔁 every day when done"` | a `daily` mark appended inside the span; span flagged; second pass adds nothing |
| RT2  | `" 🔁 every week on Monday when done"` / `" 🔁 every month on the 1st"` | `Mondays` / `monthly · 1st` |
| RT3  | short-mode `span.task-recurring > span` text `" 🔁"` | JS leaves it untouched; CSS draws the loop |
| RT4  | open li whose description has `#gtd` + `#pre` pills, rule `" 🔁 every day"` | untouched (checklist guard) |
| RT5  | `" 🔁 every day; x"` / an li without `data-task` | untouched / retried, then decorated or dropped as for dates |
| RT6  | marks off | nothing scheduled; a stale Tasks-host repeat mark is hidden by the cover rule |
| RM1  | `- [?] #task #gtd #pre Brush teeth  [repeat:: every day when done]  [created:: 2026-10-21]` | `daily`, fold 2, quiet; `Repeats every day when done⏎Next date counts from completion`; created mark unaffected and disjoint |
| RM2  | `- [ ] #task Water plants [repeat:: every day]` | `daily`; `…⏎Next date follows the schedule` (not a checklist row, so no guard) |
| RM3  | `every week on Monday when done` / `every week on Sunday` / `every Friday` | `Mondays` / `Sundays` / `Fridays` |
| RM4  | `every month on the 1st` / `every month on the last Friday` / `every month on the 2nd Wednesday` | `monthly · 1st` / `monthly · last Fri` / `monthly · 2nd Wed` |
| RM5  | `every 30 days when done` / `every 28 days` | `every 30 days` / `every 28 days` |
| RM6  | `every 1 week` / `every 3 weeks on Friday` / `every January on the 15th` | `weekly` / `every 3 weeks · Fri` / `yearly · Jan 15` |
| RM7  | `every week on Tuesday, Friday` / `every week on Tuesday and Friday` / `every weekday` | `weekly · Tue, Fri` (both) / `weekdays` |
| RM8  | `every April and December on the 1st and 24th`; `every constructor`; `every week on constructor`; `every constructor on the 1st` | each unknown valid-charset rule is verbatim; `when done` is omitted from the label and retained in the tooltip |
| RM9  | `(repeat:: every week)` / `[ repeat:: every  day ]` | `weekly` / `daily` |
| RM10 | `Every Day When Done` | `daily`; tooltip `Repeats Every Day When Done⏎Next date counts from completion` |
| RM11 | cursor inside the field / in its folded run | reveals that field only / unfolds to fold 0 |
| RM12 | `- [x] #task #gtd #pre Old [repeat:: every day]` (closed member) | mark shown (guard covers open rows only), resting tone |
| RN1  | `[repeat:: weekly]`, `[Repeat:: every day]`, `[repeat :: every day]`, `[repeat:: every day; when done]`, `[repeat:: every\tday]`, `[repeat:: every day]`, tab padding, two `repeat::` fields, `[repeat:: every day)` | no mark (pill; repair-flag selector covers `repeat`); repeated ASCII spaces and uppercase cadence remain valid |
| RN2  | `- [?] #task #gtd #pre Brush [repeat:: every day]` / `- [ ] #task Brush #gtd #post [repeat:: every day]` | no mark on either (the guard follows membership, not the glyph slot); the pill keeps the dashed orange flag |
| RN3  | ``- [ ] `[repeat:: every day]` `` | untouched (code) |
| RR1  | reading view postprocessor invoked on a PRE/POST li root or containing wrapper; open li text holds `[repeat:: every day]` / `… when done`; closed li holds `[repeat:: every day]` | no mark / `daily` mark for permitted `when done` and closed rows, regardless of root shape |
| RO2  | rollover over a rendered repeat mark | untouched; no error |
| RA1  | `api.dateMarks.fields` / `api.dateMarks.model("repeat", "every day")` | unchanged four fields / `null` |
| RA2  | `api.dateMarks.render(host, "created", "2026-10-07", {time: "19:15"})` | a `19:15` mark with `data-time="19:15"` and `Created Wed, Oct 7 at 19:15 · today`; `{time: "7:15"}` renders the plain `today` mark; `fields` unchanged |
| ST1  | `*2026-10-07 16:39* — Ping Alice` | `16:39` · `Wed, Oct 7 at 16:39 · today` |
| ST2  | `*2026-10-06 22:10* — x` | `yesterday` · `Tue, Oct 6 at 22:10 · yesterday` |
| ST3  | `*2026-09-30 08:12* — x` | `Sep 30` · `Wed, Sep 30 at 08:12 · 7 days ago` |
| ST4  | `*2025-07-07 00:00* — x` | `Jul 7, 2025` · `Mon, Jul 7, 2025 · 457 days ago` |
| ST5  | `*2026-10-07 00:00* — x` | `today` · `Wed, Oct 7 · today` |
| ST6  | `*2026-10-07 15:02 · 🤖 athena.research.91.grk* — x` | `15:02`; the agent name stays as text |
| ST7  | `_2026-10-07 16:39_ — x`, and the same on a `- [ ]` line | `16:39` |
| ST8  | `*2026-10-09 09:00* — x` | `Fri` · `Fri, Oct 9 at 09:00 · in 2 days` |
| SL1  | `*2026-10-07 06:55 · 2026-10-05 → 2026-10-11* — 🎲 P1 roll` | `06:55 · Oct 5 → Sun` |
| SL2  | `*2026-09-26 → 2026-10-01* — x` | `Sep 26 → Oct 1` |
| SL3  | `*2026-10-07 06:55 · 2026-10-08* — x` | `06:55 · tomorrow` |
| SL4  | `*2026-10-01* — x` | `Oct 1` |
| SN1  | `*2025-02-30 18:30* — x`; `*2026-10-07 06:55 · 2026-13-01* — x` | untouched (invalid date; the whole lead is rejected) |
| SN2  | `*2026-10-07 15:02 · research.91.grk* — x` | untouched (not a valid signature) |
| SN3  | `*2026-10-07 16:39* - x`; `*2026-10-07 16:39* —` with no body | untouched |
| SN4  | `*2026-10-07 16:39_ — x`; `**2026-10-07 16:39** — x` | untouched |
| SN5  | `Moved *2026-10-07 16:39* — x`; the ST1 lead in a plain paragraph | untouched (not the start of a list item) |
| SN6  | `*2026-10-07T16:39* — x`; `*2026-10-07 16:39:05* — x`; inside code | untouched |
| SC1  | ST1, cursor at the first `*`, inside, or just after the last `*` | full source, no stamp decorations on that line |
| SC2  | ST1, cursor in the dash, at the body start, or at the line end | shorthand stays |
| SR1  | a rendered ST1 when the day becomes `2026-10-08` | label and tooltip become `yesterday`; `textContent` is same |

Today for RM/RN/RR/RO vectors is `2026-10-21` unless noted; ⏎ separates tooltip lines.

## Live verification (Bryan, in Obsidian)

- [ ] All four glyphs and every label form look right in light and dark themes
- [ ] The cursor or a click reveals only that field's raw text
- [ ] Vim `cw` on the word before a mark (and Backspacing that word without vim) types in order, before the mark
- [ ] Tasks-written double-spaced `[completion:: …]` fields sit with the same gap as single-spaced ones
- [ ] Created reads quiet, scheduled-today reads stronger, and closed tasks rest
- [ ] A hand-broken `[scheduled:: 2026-13-01]` shows the dashed repair pill
- [ ] The toggle restores the pills and then turns the marks back on
- [ ] Reading view, embeds, and hover previews show the marks
- [ ] Labels roll over after midnight without a reload
- [ ] Fresh, priority, and date marks sit together cleanly on one line
- [ ] Metadata Menu does not double-decorate
- [ ] Mobile (iOS) renders the glyphs
- [ ] `dash.md` and `blocked.md` Tasks results show date marks
- [ ] Clicking one opens Tasks' date editor, and right-click postpone works
- [ ] `rotten.md` and `crowded.md` (short mode) show glyphs instead of emoji
- [ ] Toggling off restores Tasks' emoji dates
- [ ] `gtd_daily.md`, `recur.md`, and `cash.md` rows show `daily`, `Mondays`, `monthly · 1st` in Live Preview and reading view
- [ ] A hand-typed `#task #gtd #pre … [repeat:: every day]` without `when done` keeps the dashed orange repair pill
- [ ] A note stamped today shows only its time, an older one shows only its day, with the exact datetime on hover, in Live Preview and Reading view
- [ ] Typing in a note never changes its shorthand, and putting the cursor on the stamp shows the real text
- [ ] Labels change after midnight without a reload
- [ ] Copying a Reading view row gives the full datetime on one line, and the note's bytes are unchanged
- [ ] Toggling task date marks off restores the full datetimes at once in both views
- [ ] A task captured today with a `created_at` shows `+ HH:MM`, and the tooltip says `at HH:MM`
- [ ] The caret on either piece of a minute pair stops both folds: that field shows its raw text and the other an unflagged pill; copying gives the exact bytes
- [ ] A done task with both minutes shows the lead line (`27m after it was created`) in its tooltip
- [ ] A hand-broken companion (`[created_at:: 2026-10-07 19:15]`) shows the dashed repair pill while its partner shows the plain day
- [ ] `dash.md` Tasks results hide a valid companion and show the minute on the created or done mark
- [ ] Reading view of a note with a captured task shows `+ HH:MM` and hides the companion; copying the row still gives the companion's bytes
- [ ] Tabbing to a minute mark in reading view or `dash.md`, or tapping one on iOS, shows its tooltip, and a click on a Tasks-host mark still opens Tasks' date editor
- [ ] `+ 19:15` relabels to `+ yesterday` after midnight without a reload
- [ ] `O` at 19:15 writes a task that shows `+ 19:15`
- [ ] `Ctrl+Enter` at 19:42 closes a task that shows `✓ 19:42`
- [ ] Closing a recurring task with `Ctrl+Enter` gives only the closed occurrence a minute, and the next occurrence carries none
- [ ] Reopening a task closed with `Ctrl+Enter` drops the minute, and its line no longer carries `closed_at`
