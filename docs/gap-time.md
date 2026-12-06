# Gap Time

Gap Time is the untracked time inside each day's span: the minutes between
the first timed Pomodoro's start and the last timed session's end that no
session covers. Bob computes every value from the ledger at read time.
Gap Notes annotate those gaps without storing geometry: a `## Gaps` pin is
a note, never a range, duration, or counter. Span, tracked time, Gap Time,
coverage, and Worked stay identical with or without notes. Nothing else is
written for Gap Time: no `gap::` keys, no frontmatter counters.

Gap Time is absence of a session record, not evidence of idleness,
distraction, or waste.

## Definition

For canonical daily note D, at instant _now_ (today) or day end (past days):

- **Timed session:** a `## Pomodoros` row with a `**HHMM-HHMM**` span that
  is closed (`[x]` with `[t::]`/`[off::]` or a legacy bare span). Today
  only, an open row that has already started (running, including overdue)
  also counts, occupying `start → now`. Never counted: `()` placeholders,
  zero-length rows, canceled `[-]` rows, rows not yet started, and open rows
  on past days (those get an `open_past_pomodoro` warning).
- **Intervals** are half-open `[start, end)`: touching sessions neither
  overlap nor gap. A row whose end is before its start wraps (`end + 1440`)
  and is clamped to D's `[00:00, 24:00)` frame. Time a previous day's row
  carries past midnight is not part of D. Rows sort by time, never by file
  order. The written range is authoritative for position; credit fields are
  ignored for geometry, though credit totals elsewhere are untouched. Times
  are ledger wall-clock.
- **Span:** `[min start, max end]` over timed sessions. No timed session
  means no span: every value is missing, never zero.
- **Tracked:** the measure of the union of timed intervals. `worked` and
  `off_clock` split it by clock; `overlap` is reported separately as a
  diagnostic. For a disjoint breakdown, a minute covered by both clocks
  counts once in Worked; the remainder counts in Off-clock.
- **Gap:** a maximal uncovered interval inside the span. Gap Time is the sum
  of gaps. Gaps of 5 minutes or more are _numbered_ (the `~n gap` segments
  `x=` fills) and _ranked_ by minutes descending (ties go to the earlier
  start). Sub-5-minute slivers count in the total but stay unnumbered,
  unranked, and unlabelled. A gap is `labelled` when its rank is ≤ 3 and it
  lasts at least 30 minutes.
- **Open gap (today):** the latest session end → now, while nothing runs and
  at least one session has ended. It is reported apart and never included in
  settled Gap Time or coverage. At zero elapsed tail, the state is still
  `open_gap` with zero live minutes.
- **States:** `none` (past day, no span), `not_started` (today, no timed
  session yet), `running`, `open_gap`, and `closed` (past day with a span).
  No previous-day live edge survives rollover.
- **Quality** is `ok` or `partial`. It is `partial` when warnings make the
  number doubtful: `open_past_pomodoro`, `multiple_open_pomodoros`,
  `overdue_pomodoro` (more than 10 minutes past the planned end), or
  `malformed_row`. Overlap alone is a diagnostic, never partial.
- **Periods:** period Gap Time sums the daily settled values. Coverage pools
  tracked minutes and span minutes over valid span days; it is never an average
  of daily percentages. Today's valid provisional value joins the current
  period's total and is marked "so far"; its open tail stays outside settled
  totals. Completed-period comparisons exclude today. `bob periods show`
  appends Gaps to the five existing facts and attaches the pooled
  `{value_bp, display}` coverage hint. The hint is separate from
  `period.coverage`, which reports logged-day/range coverage.

## Not Gap Time

- Off-clock time: Worked and Off-clock sessions are both tracked. Recording
  lunch off-clock _reduces_ Gap Time.
- `#untracked`: a deprecated `#off` alias. It selects the Off-clock lens; it
  does not mean a gap.
- `-k untracked`: the Off-clock Stats lens. Gap Time is clock-blind.
- The agenda's forward `events.gap` ("38m free"): a calendar free window,
  not ledger absence.
- Stats `not_tracked`: a pre-adoption day with no tracked minutes, not a gap
  total.
- Total's overlapping sum: Total sums sessions and can double-count overlaps.
  Gap Time uses the union, counted once.

## Limitations

- Ledger wall-clock: daylight-saving transitions are a two-days-a-year
  limitation. Times are read as written.
- No carry-in: time a previous day's row carries past midnight is not part of
  today. Stats homes pins an overnight `2200-0100` as `(1320, 1500)` for
  cross-day overlap detection; day-span geometry clips the same row to
  `(1320, 1440)`.
- Credit versus geometry: `[t:: Nm]` and `[off:: Nm]` change credit totals,
  never positions. A session's written range is authoritative for Gap Time.
- Overlap breakdown: a minute covered by both clocks counts once in Worked.
  `overlap` is the duration covered by two or more session intervals,
  counted once even for triple overlaps. It does not lower quality.

## The `day_span` block (schema 1, `version: 1`)

One serializer in `src/native/day_span/` produces this block for every
surface. Clients may rely only on these fields. Stats, the task agenda, the
idle Pomodoro token, and period reports reuse this block as canonical day
evidence. Periods expose it in weekly `charts.when.rows[].day_span`; clients
paint its segments and display fields without recalculating geometry.

```json
"day_span": {
  "version": 1,
  "date": "2026-11-29",
  "as_of": "2026-11-29T17:45:00-05:00",
  "state": "open_gap",
  "quality": "ok",
  "span": {"start": "07:35", "end": "17:10", "minutes": 575},
  "tracked": {"minutes": 215, "worked": 190, "off_clock": 25, "overlap": 0},
  "gaps": {"minutes": 360, "count": 12, "numbered": 9},
  "coverage_bp": 3739,
  "live": {"kind": "open_gap", "since": "17:10", "minutes": 35, "fill": "x=~1710"},
  "segments": [
    {"kind": "session", "start": "07:35", "end": "08:00", "minutes": 25,
     "clock": "worked", "name": "PLAN", "line": 31, "hue": null},
    {"kind": "gap", "start": "11:30", "end": "12:55", "minutes": 85,
     "rank": 1, "labelled": true, "segment": "~11", "fill": "x=~1130",
     "notes": [{"at": "11:30", "text": "lunch + school pickup", "line": 84,
                "start": "11:30", "end": "12:55", "minutes": 85}]}
  ],
  "gap_notes": {
    "noted": 1, "noteworthy": 8, "noted_minutes": 85, "threshold_minutes": 15,
    "display": {"summary": "◦ 1 of 8 noted · 1h 25m of 6h 00m"}
  },
  "display": {
    "span": "9h 35m", "tracked": "3h 35m", "gaps": "6h 00m", "coverage": "37%",
    "open": "35m", "open_hint": "x=~1710 fills it",
    "summary": "Day span 07:35 to 17:10, 9 hours 35 minutes: 3 hours 35 minutes tracked, 37 percent; 6 hours in 12 gaps; largest 11:30 to 12:55, 1 hour 25 minutes; open gap 35 minutes since 17:10; 1 gap noted."
  },
  "warnings": [{"code": "open_past_pomodoro", "line": 61, "message": "…"}]
}
```

- `as_of` is present only for today. `live` is present only in `running`
  or `open_gap`. A running `live` has `kind: "running"`, `since` set to the
  session start, and the session's `line`.
- Segments are chronological. Sessions may overlap one another, but gaps
  never overlap anything. The running session is a `session` segment with
  `"running": true` whose `end` is `as_of`'s minute.
- `segment` (the current `~n`) is informational only; fills never use it.
  `fill` appears only today: on each gap with a `rank` and on an open-gap
  `live`. `display.open_hint` appears only with an open-gap fill of 15
  minutes or more. See [Fills](#fills).
- `hue` is Bob's root hue slot when the producer already has it, else
  `null`. Stats producers also add `root` and `type`. Clients render the hue
  Bob reports.
- `display.summary` is the one spoken sentence every surface uses for
  accessibility. Coverage display rounds half-up to whole percent, but never
  shows `100%` while any gap minute exists and never `0%` while any tracked
  minute exists. Missing values display `–`. Summaries distinguish settled
  totals, live elapsed minutes, and doubtful rows. When at least one gap
  has a note, the sentence appends `; N gap noted` / `; N gaps noted`.
- `segments[].notes` and `live.notes` are omitted when empty. Each note is
  `{at, text, line, start, end, minutes}`: `at` is the pin, and `start` /
  `end` / `minutes` are that note's slice of the gap. The first attached
  pin also takes the gap's head, so the slices cover the whole gap.
- `gap_notes` appears only when the daily note has a real `## Gaps`
  section. It carries `{noted, noteworthy, noted_minutes,
  threshold_minutes, display.summary}` plus optional `covered`, `outside`,
  `warnings`, `empty`, `stale_empty` arrays and `empty_count` (omitted when
  empty). `noteworthy` counts settled gaps of at least `gaps.note_prompt`
  minutes (the five-minute numbering rule when the setting is `off`), plus
  any smaller gap that has a note, and today's open tail when it qualifies.
  Needs-note bullets never change these counts; the summary appends
  `· N needs note` when bullets need one. `segments[].notes` and
  `live.notes` stay authored-only. A day without the section is
  byte-identical to schema 1 without notes.
- `span.end` renders end-of-day as `24:00`, never `00:00`. Capture retains
  its existing `0000` label.
- `start_now` is present only on `bob capture-pomodoros --tasks`, only for
  today, and only while `state == "open_gap"`:
  ```json
  "start_now": {
    "gesture": "=",
    "steps": [
      {"through": "09:30", "start": "09:30", "from": "09:03",
       "adds_minutes": 27, "gaps_minutes": 122,
       "display": {"adds": "+27m", "gaps": "2h 02m",
         "tooltip": "= now starts at 09:30 · adds 27m (09:03–09:30) · gaps 1h 35m → 2h 02m",
         "spoken": "Starting now begins at 09:30 and adds 27 minutes of gap time; today's gaps become 2 hours 2 minutes."}}
    ]
  }
  ```
  Each step is one window of wall minutes ending at `through` (inclusive) in
  which a bare `=` would finally write the same `start`. Steps run from the
  `as_of` minute to the earlier of `as_of` + 60 minutes and `23:59`, in
  order. Bob computes each step with the start writer's own final resolution:
  the ceil plus the selected placeholder's calendar run with its late-join
  clamp, plus the default fit that trims an uncounted fresh start before the
  next event. It then adds one hypothetical open session at that start and
  evaluates the Gap Time engine at the later of the window's first minute and
  `start`: `adds_minutes` is the gap delta and `gaps_minutes` the resulting
  total. There is never a second formula. A window where the resolver would
  refuse carries `"start": null` and no numbers. Whether a future placeholder
  exists does not change the projection. Clients select the first step whose
  `through` is greater than or equal to their live wall minute; when no step
  applies, or the selected step has a null `start`, they show the open-gap
  fallback.

### Numbered-catalog boundary

The full reporting envelope can contain a newly bracketed gap after the last
closed end when a session is running. It counts and ranks normally but is
outside the legacy numbered catalog. `numbered` counts all gaps meeting the
five-minute rule, while `segment` is optional when there is no existing `~n`.
The engine never invents a selector and never renumbers capture to decorate
the envelope. Gap rank (longest first) and capture index (newest first) are
different orderings; both are carried so each surface can sort its own way.
Fills do not depend on the catalog: a ranked gap with no `segment`, such as
the gap just before a running row, still carries its clock-pin `fill`. See
[Fills](#fills).

## Visual language and copy deck

The day is a thread, sessions are beads, and gaps are bare thread. Worked
wears green and counted Gap Time wears red as identity inks, never a score:
the colour is constant, never escalates with size, and never reacts to the
typical line. Counted figures wear strong inks; the off-clock and open-gap
hints wear soft inks of the same hue; the thread stays bare. Worked
beads take the lane hue, off-clock beads are dashed, the open gap is a dashed
thread to a hairline now tick, and only the three largest gaps of 30 minutes
or more get quiet duration labels. The same ribbon appears in the Day Strip,
in week notes' When weave, in the Stats Dash day panel, as a terminal text
ribbon, and in the capture panel's idle view.

| Element        | Obsidian (CSS)                                                  | Mac (SwiftUI) | Terminal |
| -------------- | --------------------------------------------------------------- | ------------- | -------- |
| Track          | span-scaled, 8 px row; faint 1 px hour ticks under it           | channel: 12 pt rounded rect in a 16 pt Canvas | ~48 cells |
| Worked figure  | `--bob-stats-green` on the numerals; units mix 70% ink with `--text-muted` | `CaptureDayMetricStyle` | plain |
| Gaps figure    | `--bob-stats-red` on the numerals; units mix the same way       | `CaptureDayMetricStyle` | plain |
| Worked bead    | 6 px, 2 px radius, lane hue; 1 px notch between touching beads  | session fill clipped to channel; 1 pt seams; hue else neutral | `█` in hue |
| Off-clock bead | same hue at a light tint with a 1 px dashed outline             | same colour at 0.22 + 1 pt `[3, 2]` dashed inset stroke | `▒` |
| Gap            | 1 px hairline thread in `--text-faint`                          | unfilled channel showing through | `·` |
| Noted gap      | hollow ring at the note's slice midpoint                        | 5 pt ring at slice centre (≥ 8 pt); yields to labels | `◦` |
| Labelled gap   | `1h 25m`, 10 px tabular `--bob-stats-red`, centred with padding | in-channel; only when width + 8 pt fits | — |
| Open gap       | 1 px dashed thread to now in `--interactive-accent` at ~55%     | accent fill 0.10 + dashed accent stroke 0.6 | `┄` |
| Off-clock hint | `--bob-stats-green-soft` on the whole `◌ +… off-clock` caption | — | plain |
| Open-gap hint  | `--bob-stats-red-soft` on the whole `┄ +… open` caption         | `.secondary`, fallback only; start-now covers it | plain |
| Running bead   | filled to now with a 2 px accent leading edge                   | Now colour fill | `█` |
| Now tick       | 1 px × 12 px hairline, accent                                   | 1.5 pt primary line, full height, clamped | `│` |
| Ends           | start time left, end (or now) right; 10 px tabular muted        | edge + hour labels via shared layout; never outside | `07:35 … 17:45` |
| Doubtful data  | `◆ 1 open row needs closing` in `--text-warning`                | `.orange` text | `◆` |

Copy (exact strings, shared everywhere):

| Where              | Text                                                         |
| ------------------ | ------------------------------------------------------------ |
| Fact label / value | `Gaps` / `6h 00m`                                            |
| Today hint         | `┄ +35m open`, beside the typical line                       |
| Coverage           | `37% tracked`                                                |
| Gap tooltip        | `Gap 11:30–12:55 · 1h 25m`; today adds `· click to copy x=~1130` |
| Noted gap tooltip  | `◦ Gap 11:30–12:55 · 1h 25m · lunch + school pickup` |
| Noted count        | `◦ 4 of 8 noted` |
| Open gap tooltip   | `Open gap since 17:10 · 35m · counts once the next session starts · click to copy x=~1710` |
| Session tooltip    | `BUILD 11:00–11:25 · 25m · bob`; off-clock reads `◌ MEET 08:30–08:45 · 15m off-clock · love` |
| Running tooltip    | `BUILD running since 17:20 · 25m so far`                     |
| Start-now visible  | `= now +27m → 2h 02m`                                        |
| Start-now tooltip  | `= now starts at 09:30 · adds 27m (09:03–09:30) · gaps 1h 35m → 2h 02m` |
| Start-now spoken   | `Starting now begins at 09:30 and adds 27 minutes of gap time; today's gaps become 2 hours 2 minutes.` |
| No span            | fact `–`; no ribbon row                                      |

Rules for every surface:

- Everything carried by colour is also carried by text.
- Numerals are tabular. Updates happen at minute granularity with no
  per-second animation, and reduced motion is respected.
- Forced-colours mode maps beads to `CanvasText` and thread to `GrayText`.
- Warning treatment is reserved for doubtful data, never for a long gap.

## Surfaces

Later phases paint this contract. Fills have shipped; the other surfaces
below have not, and their public commands, flags, and goldens are
unchanged.

### Fills

A fill is a clock pin, `x=~HHMM`, at a gap's start. It records the whole
uncovered stretch containing that minute on a fresh row (see
[Placing it on today's timeline](capture.md#placing-it-on-todays-timeline)
and [Filling gaps](capture.md#filling-gaps)). The `day_span` serializer
reports these schema-1 fields:

| Field | Present when | Value |
| --- | --- | --- |
| `segments[].fill` | Today, on a gap of 5 minutes or more (one with a `rank`), whether or not it has a legacy `segment` | `x=~HHMM` at the gap's start |
| `live.fill` | Today, while an open gap has at least one elapsed minute, even below 5 minutes | `x=~HHMM` at `live.since` |
| `display.open_hint` | `live.fill` is present and the open gap is at least 15 minutes | `x=~HHMM fills it` |

Each field is absent otherwise: on past days, on sub-5-minute slivers,
while a session runs, at a zero-minute tail, and on a day without a span.

- **Executable or absent.** A token is emitted only when its start pin,
  resolved through the same uncovered-stretch helper `bob capture`
  executes, fills exactly the reported interval on the same snapshot and
  minute. A gap the resolver would place differently, such as one bounded
  by a row recorded past now, gets no token.
- **Exact minutes.** Fills use the exact current minute, so a 09:00–09:13
  open gap reports and records 13 minutes. Legacy `x=` and `~n` still round
  up to the next five-minute boundary.
- **Placeholders stay put.** A fill writes its own closed row; planned
  placeholders and their children stay byte-identical.
- **Anchored to the clock.** A copied token never retargets by index. After
  intervening edits it fills what remains of its stretch or refuses with
  the nearest executable fills.
- **Geometry.** Filling an internal gap shrinks Gap Time by exactly the
  recorded minutes. Filling the open gap extends span and tracked together
  and adds no Gap Time.
- **Clock.** The recording's clock comes from the tasks it links: all kept
  links off-clock gives Off-clock; no link or a mixed lineup gives Worked.
  An off-clock fill covers the gap without adding Worked minutes.

The whole-gap picker rows in `capture-complete`
(`~1130 gap 1130-1255 · whole 1h 25m`) come from the same helper, so a
picked clock and a reported `fill` agree.

### Stats

Gap Time is absence of recorded sessions, not evidence of idleness. Stats
derives it at read time from the same ledger as Worked: both clocks bracket
the day, overlapping intervals count once, and credit fields never rebuild
geometry.

The `span` kind appends two built-ins after `sessions`: `gaps` (settled
uncovered minutes, gray, down) and `coverage` (pooled tracked/span, green,
up). Default overview is unchanged; add them in `stats.overview` to opt in.
`-k worked`, `-k off-clock`, and `-k total` produce identical span values.
Coverage pools `num`/`den` and never averages daily percentages. Display
never shows 100% with a remaining gap or 0% with tracked minutes. Trailing
open gaps on today are excluded from settled totals.

Each report carries clock-independent `gap_time` over complete displayed
days (`by_hour` 0–23, `by_size` four buckets, `top_gaps` at most five),
bounded `day_spans` (newest 35 eligible blocks, `day_spans_truncated` when
more exist), and `health.homes.open_past_pomodoros` with a detail sample of
at most 50 `{date, path, line, time_range}` rows. One global
`open_past_pomodoro` warning names forgotten open timed rows on past days.
CSV keeps the existing header; span rows leave the clock column empty and
carry no ribbons. See [Daily Stats](stats.md).

### Agenda

`bob capture-pomodoros --tasks` adds the live `day_span` block from the same
daily-note read and Pomodoro scan it already uses for the agenda. Today's block
includes the pinned RFC 3339 `as_of`; older clients can ignore the additive
schema-1 field. While an open gap is live, today's block also carries the
additive, today-only `day_span.start_now` projection: the exact Gap Time cost
of starting a bare `=` right now, computed with the start writer's own
resolution. Human output is unchanged and still paints the `day_span` block as
a colored text ribbon on a TTY and plain text when piped. A missing day span
prints the engine's no-span summary.

`bob pomodoro -g/--gaps` prints `[GAPS <minutes>m <coverage>%]` only when the
idle line is active and the day has a span. Gap Time stays settled: a live open
gap is reported separately and does not enter the token's minute count. When
combined with `--worked` and `--last`, the idle line orders tokens as
`[WORKED …] [GAPS …] [LAST …]`. The option is native-only and the
`BOB_CLI_USE_SCRIPT` fallback rejects it.

### Periods

`bob periods show` adds the sixth Gaps fact, its pooled coverage hint, and
`charts.when`: a seven-day weave for weeks and clipped span columns for
quarters, ISO years, and all time. The period brief carries the same Gaps and
Coverage facts. Day briefs add Gap Time, Coverage, and up to three ranked
settled gap ranges. See [Period reports](periods.md#period-reports) for the
wire contract. The producer emits shared evidence; the Obsidian renderer is a
separate plugin phase.

### Obsidian

The Day Strip carries GAPS as its sixth fact with a today-only
`┄ +<open> open` hint (its own keyboard stop opening Stats with D pinned and
`gaps` focused), and the shared day ribbon above the lanes: sessions as beads
in the lane hue (off-clock beads dashed), gaps as neutral hairlines labelled
in the Gaps red ink only where bob marks them `labelled`, the open gap as a
dashed accent thread to a now tick, and the running bead ending at now.
Hovering shows the exact copy-deck tooltips; clicking a gap (today only)
copies its `x=~HHMM` fill verbatim, clicking a session opens its ledger
line, and clicking blank track
opens Stats with D pinned and `gaps` focused. The ribbon is one `role="img"`
tab stop with bob's spoken summary; Left/Right walk segments and Enter acts.
A 60-second clock advances only the live edge from bob's `as_of`; settled
totals stay authoritative. `Toggle Day ribbon` and `stats.day_ribbon`
(default `true`) hide or restore the ribbon while leaving GAPS available.
See [Day strip](stats.md#day-strip) for the contract and budgets. Period notes
render the producer's `charts.when` data in the stats strip: weeks show seven
compact day ribbons on one hour axis, while quarters, ISO years, and all time
show clipped span columns with tracked time below and gaps above. The chart
switch includes When, and the selected view is remembered separately from the
Day Strip setting. A live week row shares the Day Strip's minute timer even
when that ribbon is hidden. Older Bob versions without `charts.when` keep the
saved When choice and render the best supported Roots/Types fallback.

The Stats Dash paints `gaps` and `coverage` as span tiles (Bob's headline,
color, and direction) and a minutes-axis span-bar chart: height is the day's
span, tracked is solid below, gap time is bare above. The Gap time family
shows the selected day's ranked gaps and today's `x=~HHMM` fill, plus the
window's size buckets and hour heatmap from parent `gap_time`. Missing
coverage hatches. Older Bob without `gap_time`/`day_spans` degrades without
probing. See [Obsidian Stats block](stats.md#obsidian-stats-block).

### Capture panel

The empty capture panel paints a channel ribbon immediately beneath
Today: a recessed rounded track running from the day's span start to the
live edge. Sessions fill the channel; wherever no session sits, the channel
shows through, so gap length reads as area. The full form has three rows —
a hero line, the 16-point track, and an 11-point hour axis — while the
compact form is one text line.

The hero line leads with the day's settled Gap Time beside coverage:
`Gaps 1h 35m · 48% tracked`, plus `· ◦ N noted` when bob reports noted
gaps. While an open gap is live and bob supplies a step for the current
minute, the right side projects the cost of starting now —
`= now +27m → 2h 02m` — with bob's fill hint (`· x=~0903 fills it`) when it
fits. The projection hides while a session runs; against an older bob
without `start_now`, the right side falls back to today's `┄ 23m open` text
and `display.open_hint`. Nothing in the hero line turns orange for gap
length; partial quality replaces the coverage portion with an orange `◆`
indicator for doubtful data.

On the track, touching or overlapping sessions join with a 1-point seam,
never a rounded notch. Gap labels sit inside the channel and appear only
where bob marks the gap `labelled` and the measured label plus padding
fits; note rings sit at the note slice's centre and yield to labels. The
open tail wears the established open-gap accent, and a now marker spans the
track at the live edge. The axis pins the span start (leading) and `now` or
the span end (trailing) at the edges, with hour ticks strictly inside the
domain; a shared label layout hides any label that would overlap a neighbour
or an edge label and never places one outside the bounds. The Calendar rail
below routes its tick labels through the same layout, so edge hour labels
align inward and the free-time label (priority 1000) beats colliding hour
labels. All geometry is a pure
CaptureCore plan; the view only draws the planned primitives.

Settled totals always come from `display`; the open gap extends beyond the
settled span and never joins settled minutes or coverage. Live minutes
advance one whole minute at a time from the offset-aware `as_of`; a backward
clock never retracts, and yesterday's row hides on rollover. Missing span,
`not_started`, `none`, missing/null `day_span`, and unsupported versions draw
no row. The ribbon shows even with no open groups, sits fixed after title and
before headline, tries its compact form before the group/Calendar/Later-today
fold ladder, ticks each minute only for live running/open-gap ribbons, and
speaks Bob's `display.summary` with advancing live minutes in its value —
plus the projection's spoken text while a step applies, with the step's
tooltip in help. Gap Time records absence of sessions, not idleness, and
hints are read-only text in this phase with no clicks or copy actions.

### Menu bar

Hammerspoon's Pomodoro status item is a read-only consumer of
`bob pomodoro --show-stale --worked --last --gaps`. It paints bob's idle
tokens and never recomputes Gap Time. An older `bob` that rejects `--gaps`
(exit 2) falls back to `--show-stale --worked --last`, then to
`--show-stale --worked` if `--last` is also unknown.

The idle parser accepts an optional `[GAPS <minutes>m <percent>%]` token
between `[WORKED …]` and `[LAST …]`. The token is omitted when the day has
no span. Any other unknown idle token still hides the item.

The idle tooltip and dropdown gain a disabled
`Gap time today 6h 00m · 37% tracked` line from that token (minutes
formatted like bob's `display.gaps`, coverage taken as bob printed it). The
menu-bar title is unchanged.

When `[LAST HHMM-HHMM]` gives today's last end, the Fibonacci `φ Nm`
reminder anchors to that end so it tracks the true open gap. With no last
end, the reminder keeps the app-local anchor. Wake and unlock re-anchor to
now only when no last end is known; with a last end they keep that ledger
end.
