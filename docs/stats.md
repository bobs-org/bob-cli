# Daily Stats

Stats derives durable daily values from the vault and records only review-walk
answers, which freshness stamps cannot recover. bob-cli owns the metric meanings;
the terminal and Obsidian views consume the same JSON model.

`bob stats` is the terminal glance. The Obsidian Stats page
(`dash_stats.md`, STATS chip on the dashboard) is the same report drawn
by the `bob-stats` block; see [dashboard.md](dashboard.md#child-pages).
Journal files under `.bob/stats/review/` travel with the vault; see
[vault-git-sync.md](vault-git-sync.md#stats-review-journal). The
[`bob stats` CLI reference](reference/cli/stats.md) indexes the command.

This document defines the v1 review journal written by `bob-ledger-tools` and
`bob-navigation-hotkeys`. The journal is append-only and per host. It contains no
task text or derived metric values.

## Review journal

Each host appends to its own monthly file:

```text
.bob/stats/review/YYYY-MM.<host>.jsonl
```

The vault `.gitignore` must allow `!/.bob/stats/**/*.jsonl`, following the
`.bob/gkeep/imports/*.json` exception. That allowance is part of the Git
sync runbook
([vault-git-sync.md](vault-git-sync.md#stats-review-journal)). Readers
union the host files; the vault `.gitattributes` also union-merges the journals so
concurrent appends from different hosts survive a Git merge. Readers never rewrite
them. Duplicate events are
harmless because `reviewed` counts distinct row keys per day.

One line records one row answered by a committed review gesture:

```json
{"v":1,"ts":"2026-10-12T05:41:07-04:00","day":"2026-10-12","host":"apollo","kind":"review.answer","tier":"next","outcome":"keep","key":"sase.md#^fix-failed-agents","plugin":"bob-navigation-hotkeys@2.19.0"}
```

| Field | Meaning |
| --- | --- |
| `v` | Event schema version, currently `1`. |
| `ts` | Local timestamp with an explicit UTC offset. |
| `day` | Local calendar day of the review landing, `YYYY-MM-DD`. |
| `host` | Sanitized `os.hostname()`: lowercase, cut at the first `.`, non-`[a-z0-9-]` → `-`, trimmed; fallback `host`. `Kellys-MBP` becomes `kellys-mbp`, matching the `vault(kellys-mbp)` label. |
| `kind` | `review.answer`. |
| `tier` | The freshness evaluator's tier string, copied verbatim. |
| `outcome` | `keep`, `done`, `drop`, `defer`, `lane`, `route`, `today`, `sequence`, `card`, `checklist`, or `decay:<action>`. A Task Card answer maps from the after-line: `[x]`/`[X]` → `done`, `[-]` → `drop`, scheduled date moved past today → `defer`, a new `dependsOn` id → `sequence`, otherwise `card`. |
| `key` | The review walk's stable row key. |
| `plugin` | `<writer>@<manifest version>`, for example `bob-navigation-hotkeys@2.19.0`. Earlier lines may carry `@2.x`. |

Readers accept both the shipped decay spellings (`decay:notNow`,
`decay:level:0`, `decay:lessOften`) and the normalized forms
(`decay:not_now`, `decay:level_0`, `decay:less_often`); any other
`decay:<action>` without whitespace also counts as recognized, so new decay
actions stay additive and journal files are never rewritten. Any other
unknown outcome lands under `other` in the per-day outcome parts.

The versioned `api.stats` namespace on bob-ledger-tools exposes
`append(event)` and `host()`. `host()` returns the sanitized hostname used
for both the file name and the event `host` field. `append` serializes through
one queue, creates the journal directory and file when needed, and rejects
failed writes (validation errors carry `code: "invalid_review_event"`).
Navigation calls it only after a successful task write. A journal failure
never fails the answer: the event stays in an in-memory retry queue (cap 500;
oldest dropped with a counted warning). Missing or old `api.stats` shows one
Notice per session, “Update Bob Ledger Tools to record review stats”, and
keeps retrying quietly. A write-failure burst shows one Notice, “Review
answer not recorded — will retry”; a later successful drain shows “Review
journal recovered: N answers written”. Validation rejects are dropped with a
console warning instead of retrying forever.

## What gets recorded

The journal records an answer only when the gesture began on a validated `]s`
landing and its write committed:

- Resolving answers from `continueReviewWalkAfter`: completion, lane change,
  route, Today link, and resolving Task Card writes.
- Stay answers made through a successful freshness stamp.
- Successful decay-card decisions (`notNow`, `level:N`, `lessOften`, `reword`,
  `drop`, and `keep`).
- Completed PRE/POST checklist rows. They are recorded as `checklist`, but do
  not contribute to `reviewed` by default.

Navigation and skips, Ctrl+Shift+M moves and filings, off-landing stamps, refusals, no-op
writes, unlink/reopen, automation, sync, and reloads do not create events.
Sending a row elsewhere is not an answer; a later answer on that row is recorded.

`reviewed(D)` is the number of distinct row `key`s answered on day D in
decision tiers (all tiers except `pre` and `post`). `keep_rate` uses the last
answer for each row key per day among PENDING and NEXT. A replied lane row that
is answered in GMAIL counts in `reviewed` but not in `keep_rate`, which
measures the daily lane check: there the question is the reply, not the lane.
An answer in REVIEW, recorded as `in_review`, is left out the same way: there
the question is what the agent returned. So is an answer in REF, recorded as `ref`,
because a reading task there can come from any group.
These definitions make duplicate lines from a double press or two hosts
harmless.

If the POST review checklist was closed on D but no host wrote a journal event
for D, `reviewed(D)` is unavailable (`null`) with a journal-gap warning. It is
never silently reported as zero. Each host's last event time provides a stale
writer signal.

## Conformance vectors

The machine-readable vectors live in
[`tests/fixtures/stats/review_answers.json`](https://github.com/bobs-org/bob-cli/blob/master/tests/fixtures/stats/review_answers.json).
They pin the writer's outcome mapping and which recorded events contribute to
`reviewed`; the stats reader uses the same fixture. Navigation tests mirror the
same cases. `reviewed` excludes PRE/POST checklist events while still retaining
them in the journal.

The selected Stats metric branch counts `#ref` reading tasks in Done, Created,
and Dropped as a separate `ref` kind part. Those derived task metrics are read
from vault data and are not journaled here.

## Engine principle

Reports derive every number at read time from vault data and never write:
no caches, no stamps, no daily logging habit. Stats records only what the
vault cannot supply later. One is the journal above, because freshness stamps
cannot recover review answers. The other is
[collected daily tallies](#daily-tallies), which come from outside the vault.
Only `bob stats collect` and `bob nightly` write those, and only as daily
values. No total is ever stored. Reports are deterministic for a fixed clock (`BOB_NOW`): one vault
pass feeds all metrics, and repeated calls return byte-identical JSON.

## Metric kinds

Seven configurable kinds share the common `label`, `unit`, `direction`, `color`,
`since`, and `description` fields. Palette values are color names
(`orange`, `violet`, `green`, `blue`, `gray`), never hex.

- `pomodoro`: closed `[x]`/`[X]` ledger rows under `## Pomodoros`.
  `measure: minutes` (default) uses each row's recorded minutes on the
  metric's [clock](#clocks): Worked (the default) reads `[t:: Nm]` or the
  legacy stopwatch, Off-clock reads `[off:: Nm]` and bare closed timed rows
  (counted by their span), and Total reads both. Off-clock rows stay out of
  Worked minutes, counts, homes aggregates, and the Day strip. When both keys
  appear, `[t::]` wins. An optional `clock: worked|off-clock|total` pins the
  metric's clock.
  Range-less rows stay `missing`. `measure: count` counts matching
  rows on the clock. `themes` / `exclude_themes` filter uppercase composite
  components (`PLAN + SASE` splits its minutes across both parts, remainder to
  the first); unnamed rows are `(unnamed)`. Count mode attributes each row to
  its first matching component so parts add up to the total. `in:` /
  `exclude_in:` match a linked task's residence chain with the same
  path, basename, and parent-ancestry rules as task `in:`. Minutes mode
  keeps those tasks' even shares and re-splits type parts only when a filter
  removes a task share; count mode keeps the session when any task matches and
  picks the lead home among kept tasks. Whole unlinked sessions never
  match `in:` and are never removed by `exclude_in`. A leftover `review:`
  key is ignored like any other unknown key. Count mode counts a session once
  if any share remains and chooses the lead home among the kept tasks. Home
  and `in:` filters AND with `themes` / `exclude_themes`.
- `tasks`: `event: created` (any status on its created date), `done`
  (status type `DONE` with a completion date), or `dropped` (status type
  `CANCELLED` with a cancelled date). `recurring: exclude` (default), `only`,
  or `include`. `tags_any` / `tags_all` match whole case-insensitive tokens;
  `task_kind: task|prj|ref` filters the kind part (precedence `^prj`, then
  `#ref`/`^ref`, then task); `in:` matches note paths, basenames, or parent
  ancestry. The canonical daily note's `^gtd` row is always excluded.
- `checklist`: chores matched by all `tags` (exact case-insensitive tokens)
  plus an optional normalized `match` description substring, read from any
  indexed note (including archive rows mapped to their source residence).
  Recurring instances count. Chore identity strips inline fields, tags, and
  block IDs, collapses whitespace, and lowercases. An instance is outstanding
  on [`min(scheduled else created, completion)`, `completion`] so an early
  completion is met on its completion day. `measure: ratio` (default) reports
  met/due in basis points with pooled `num`/`den`, `count` reports chores
  met, `bool` reports whether every due chore was met. Nothing due is
  `null`/`missing`, never zero. A reopened row with a stale `[completion::]`
  is outstanding.
- `field`: one typed daily value from the day's canonical daily note.
  `field` names the key; `source` (default `either`) picks YAML frontmatter,
  `key:: value` body lines, or frontmatter-first with inline fallback only
  when the key is absent (a present but invalid value never falls back).
  Counts are non-negative integers, minutes accept `30m` / `1h 30m`, bools
  accept `0`/`1` / `true`/`false` / `yes`/`no`.
- `journal`: `select: reviewed` counts distinct row keys answered per day in
  the configured tiers; `select: keep_rate` reports the keep share (last
  answer per key, basis points) among `pending`/`next` rows. `tiers:
  decision` (every tier except `pre`/`post`), `all`, or an exact tier list.
  Duplicate lines and multiple hosts never inflate a day: the latest event
  per key wins (by instant, then path, then line).
- `formula`: integer arithmetic over metric IDs: literals, unary minus,
  parentheses, and `+ - * /` with checked math (half-away-from-zero
  division; division by zero and overflow are `null` with a reason, never a
  panic). Null inputs propagate null with the worst input quality.
- `span`: settled Gap Time inside the day's timed-Pomodoro envelope.
  `measure` is required: `gaps` (minutes, default color gray, direction
  down) or `coverage` (ratio, green, up). Geometry unions both clocks and
  ignores `-k` / `clock:`. There is no task, type, or `in:` filter. An
  eligible day without a span is `null`/`missing` with reason `no timed
  Pomodoros`. Coverage sets `num` to tracked minutes and `den` to span
  minutes, value in basis points; aggregation pools those, never averages
  daily percentages. Display never shows 100% with a remaining gap or 0%
  with tracked minutes. Trailing open gaps on today are excluded from
  settled gaps and coverage. Adoption follows the first `## Pomodoros`
  heading, the same boundary as Worked.

## Built-in catalog

Built-ins are literal config entries validated exactly like custom metrics,
not a separate code path. `ref_in_done = yes`: `#ref`/`^ref` reading tasks
count in `done`, `created`, and `dropped` and appear as the `ref` kind part.

| ID | Kind and parameters | Unit / color / direction | Definition |
| --- | --- | --- | --- |
| `worked` | pomodoro, minutes | minutes / orange / up | Minutes in closed Pomodoros. Open Pomodoros are plans and never count. |
| `reviewed` | journal, reviewed, decision tiers | count / violet / up | Distinct walk row keys answered on day D in decision tiers. |
| `done` | tasks, done, recurring exclude | count / green / up | Non-recurring DONE tasks completed on D, minus the daily `^gtd` row. |
| `created` | tasks, created, recurring exclude | count / blue / neutral | Non-recurring tasks created on D, any status, same exclusions as Done. |
| `net` | formula, `created - done - dropped` | signed / gray / down | Daily flow balance; the headline is the window total, and the delta reads shrinking/growing/flat from that same total. |
| `review_closed` | checklist, tags gtd+post, match Morning review, bool | bool / violet / up | The `#gtd #post` Morning review chore completed on D. |
| `dropped` | tasks, dropped, recurring exclude | count / gray / neutral | Non-recurring CANCELLED tasks cancelled on D, same exclusions as Done. |
| `habits` | checklist, tags gtd+pre, ratio | ratio / green / up | `#gtd #pre` chores met on D over chores due on D. |
| `keep_rate` | journal, keep_rate, pending+next | ratio / violet / neutral | Keep share of PENDING/NEXT answers on D. |
| `review_time` | pomodoro, minutes, `in: [gtd]` | minutes / orange / neutral | Minutes attributed to tasks in, or rooted at, `gtd`, the GTD area that roots each daily `^gtd` row; redefine `stats.metrics.review_time` if your review lives elsewhere. |
| `sessions` | pomodoro, count | count / orange / neutral | Closed Pomodoro rows on D; a credit-neutral coalesced row counts as one session and preserves each task's minutes. |
| `gaps` | span, gaps | minutes / gray / down | Settled uncovered minutes inside the day's span of timed Pomodoros. Open trailing gaps on today are excluded. |
| `coverage` | span, coverage | ratio / green / up | Pooled tracked minutes over span minutes. Pools `num`/`den`; never an average of daily percentages. |

## Clocks

A closed Pomodoro sits on one of two clocks, and Stats reads three **lenses**
over them. The lens is the `bob stats -k` clock; JSON and config spell it
the same way.

| Lens | Value | Counts |
| --- | --- | --- |
| Worked | `worked` | Rows with `[t:: Nm]` (or the legacy stopwatch), in recorded minutes. The default. |
| Off-clock | `off-clock` | Rows with `[off:: Nm]`, plus bare closed timed rows counted by their span. |
| Total | `total` | Both clocks. It sums session minutes (or session counts), so overlapping sessions count twice; it is neither occupied nor free time. |

Each row has exactly one classification. A closed row with both keys is
Worked using `[t::]` and raises a conflict diagnostic. A closed placeholder
`()` counts on neither clock. Closed history is never reinterpreted from
today's task tags: a later `#off` edit or `offclock:` change shows up as
drift, not as a new total. Toggling an area or project `offclock:` default —
or narrowing it with an `offclock_types:` list — only changes new decisions;
earlier love-rooted `[t::]` sessions drift by design. Counts count the
selected sessions, not minutes.

**Selection.** `-k/--clock worked|off-clock|total` on `bob stats` and
`bob stats show` sets the request lens (default Worked). The hidden aliases
`on` (`worked`), `off` and `untracked` (`off-clock`), and `all` (`total`) parse
to the same report; help, completion, and JSON only name the canonical values. The lens applies to every Pomodoro metric without a
configured `clock:`; a configured clock always wins and appears in that
metric's `parameters.clock`, which carries the effective clock for every
Pomodoro metric, including Worked. A bad `clock:` value, or `clock:` on a
non-Pomodoro kind, invalidates only that metric with an `invalid_metric`
warning. Tasks, fields, checklists, journals, and formulas never follow the
lens: a formula reads each Pomodoro dependency on its configured clock
(Worked unless pinned), hidden inputs included, so a formula's value is
the same in every report.

**Labels and direction.** Pomodoro labels follow the effective clock, so
a pinned metric stays honest in a report on another lens:

| Id | Worked | Off-clock | Total |
| --- | --- | --- | --- |
| `worked` | Worked | Off-clock | Total |
| `sessions` | Sessions | Off-clock sessions | Total sessions |
| any other | configured label | label · off-clock | label · total |

Off-clock and Total Pomodoro metrics have `direction: neutral`; Worked keeps
its definition's direction. Definitions never describe off-clock values as
worked minutes.

**Coverage.** Worked keeps its inferred start. Off-clock adoption is the date
of the first closed off-clock session in the indexed history (bare legacy
spans included), regardless of the requested window or a metric's home
filter. Off-clock and Total metrics are `not_tracked` before that date, in
prior windows, grouped points, rolling medians, and typical days alike,
rather than zero. A later metric `since:` or the global floor can move the
start forward. With no adoption evidence, `clock.since` is `null` and no
date is invented.

**Filters and sub-shares.** A metric's theme and home filters apply to the
chosen clock. Total points, buckets, and `parts_summary` rows carry the exact
off-clock contribution as `off_clock`; in the Worked lens a point's
`off_clock` is the off-clock amount that lens left out under the metric's
filters, and the Off-clock lens omits it. The key is omitted when zero and never appears on non-Pomodoro
metrics. Contributions are carried through aggregation, never re-split from
rounded totals. The same facts also arrive as ready-made worked and
off-clock components; see [Clock breakdowns](#clock-breakdowns).

**Quality of the ledger.** Every report counts, over the displayed window and
whatever the active lens hides: closed off-clock sessions, rows without a
duration key (`unstamped_sessions`), rows with both keys
(`clock_conflicts`), keyed rows whose key disagrees with the verdict
recomputed from their fully resolved counted Task Links (`clock_drift`),
and minutes covered by two or more closed timed sessions
(`overlap_minutes`, computed from the real time ranges, so a triple overlap
never inflates it; clock totals never subtract it). An empty fully resolved
lineup uses the shared Unlinked verdict, so a keyed off-clock row with no
counted links drifts and a keyed Worked row does not. Drift resolves the
same effective clock the writers stamp: `#on` wins, then `#off` (or a
deprecated alias), then the nearest area/project clock policy on the task's
root walk (an `offclock_types:` list decides whatever the note's `offclock:`
says; otherwise the nearest `offclock: true|false`), then on-clock. `note_tasks` scans skip frontmatter and fenced
examples, ordinary links honor the global filter, embedded links do not,
and same-note Event Tasks win for empty targets. Overlap uses date-aware
coordinates, so an overnight session can overlap the next day's early
session when both ledger dates fall in the window. Stats never rewrites a
row. See [Health](#data-model-and-quality) for the keys and warning codes.

## `stats:` config

```yaml
stats:
  range: 4w            # default window; 7d/4w/3m/1y, Nd/Nw/Nm/Ny, all, or
                      # inclusive YYYY-MM-DD..YYYY-MM-DD
  overview: [worked, reviewed, done, created, net, review_closed]
  hide: []            # suppresses lists and default selection, never evaluation
  since: 2026-06-01   # optional global floor for inferred tracking starts
  period_strip:
    top_roots: 5      # period stats strips chart the 5 biggest root parents;
                      # the rest fold into "N more". Integer 1–8; default 5.
  metrics:
    sase_time:        # pomodoro
      label: SASE time
      kind: pomodoro
      measure: minutes
      in: [sase]
    family_time:      # pomodoro pinned to a clock
      label: Family time
      kind: pomodoro
      clock: off-clock
    sase_blog_time:   # measures blog time on its own
      label: SASE blog time
      kind: pomodoro
      measure: minutes
      in: [sase_blog]
    ref_done:         # tasks — note task_kind, not kind
      label: Ref done
      kind: tasks
      event: done
      task_kind: ref
    habit_count:      # checklist
      label: Habit count
      kind: checklist
      tags: [gtd, pre]
      measure: count
    energy:           # field
      label: Energy
      kind: field
      field: energy
      source: either
      unit: count
    all_reviewed:     # journal
      label: All reviewed
      kind: journal
      select: reviewed
      tiers: all
    done_and_dropped: # formula
      label: Done and dropped
      kind: formula
      expr: done + dropped
      unit: signed
    idle:             # span; omit from overview unless opted in
      label: Idle
      kind: span
      measure: gaps
```

`numbers` and `collect` have their own section,
[Daily tallies](#daily-tallies).

Opt into Gap Time on the glance with `overview: [worked, gaps, coverage, done]`.
The default overview stays the original six.

**Defaults.** Missing config file, absent `stats:` block, and unknown keys
(including plugin-only `bob_path` and `day_strip`) all fall back to
defaults: range `4w`, the six-metric overview, no hides, no global since,
`period_strip.top_roots` 5. `stats.period_strip.top_roots` limits only the
period strip's Roots chart (an integer 1–8; 8 is the palette size). Absent
or `null` means 5. An out-of-range integer is clamped; any other value uses
5. Either invalid case adds a `period_strip_top_roots_invalid` warning to
`bob periods show` naming the key and the config path; it never fails the
load or the command. The Day strip, the Stats dash, and briefs keep their
root lists.
A custom entry whose ID matches a built-in replaces the whole definition
and is marked `redefined`; an invalid replacement removes that metric with
a warning instead of silently falling back.

**Validation.** A malformed/non-mapping `stats` block or an invalid
top-level `range`, `overview`, `hide`, `since`, or `metrics` container is a
configuration error naming `stats.<key>` and the config path (exit 2 in the
future CLI); it never breaks the `plan:`, `freshness:`, or `highlights:`
loaders. `period_strip.top_roots` is the exception: a bad value never fails
the load (see Defaults). A malformed metric entry is a local warning naming
`stats.metrics.<id>.<key>`; unrelated metrics keep working. Formula
references to unknown metrics and dependency cycles invalidate the affected
definitions (plus downstream dependents) with local warnings.

**Invalid values:**

- `stats.period_strip.top_roots` outside 1–8, or a non-integer, warns
  (`period_strip_top_roots_invalid`) and uses the clamped or default value.
- Unknown overview/hide names produce warnings, not errors.
- Unknown explicit metric IDs in a request are usage errors.
- Incompatible `unit` values for a kind drop that entry with a warning
  (`signed` is accepted for formulas, e.g. `net`; `unit: ratio` is rejected
  for formulas because they have no num/den). There is no unit fallback.
- `clock` accepts only `worked`, `off-clock`, or `total`, and only on
  `pomodoro`; anything else (including `clock` on `span`) drops that entry
  with an `invalid_metric` warning.
- An invalid `stats.numbers` or `stats.collect` entry warns
  (`invalid_number`). Reports skip only that tally, but `bob stats collect`
  writes nothing until the config is fixed.
- Missing required fields (`label`, `kind`, task `event`, field `field`,
  formula `expr`, journal `select`, span `measure`) invalidate that metric
  entry only. Span `measure` must be `gaps` or `coverage`.

<a id="daily-numbers"></a>

## Daily tallies

A daily tally is a whole number, zero or more, kept as a property in that
day's note:

```yaml
commits: 119
plans: 41
capacity: 66
```

Most tallies count something, and a longer period adds up its days. A percent
tally, such as average agent capacity, takes the mean of its days instead.

Bob collects it from a command after the day is over, or you type it yourself.
Either way it is an ordinary `field` metric that reads frontmatter only, so
`bob stats show commits` works without further setup.

<a id="numbers-config"></a>

### Tallies config

```yaml
stats:
  collect:
    host: athena
    sources:
      sase:
        command: sase stats project -r {date} -j
        require: { /freshness/status: confirmed }
        timeout: 120
      capacity:
        command: bob agents capacity -d {date} -f json
        require: { /status: complete }
  numbers:
    - { id: commits, label: Commits, from: sase, value: /data/portfolio/output/commits }
    - { id: plans, from: sase, value: /data/portfolio/output/plans_committed, since: 2026-09-28 }
    - { id: pages_read }
    - id: capacity
      from: capacity
      percent: /percent
      detail:
        - { id: agents_queued, label: queued, value: /queued }
        - { id: queue_minutes, label: avg wait, minutes: /queue_minutes, per: agents_queued }
```

`numbers` is an ordered list of up to six tallies. An empty or absent list turns
everything here off.

| Key | Meaning |
| --- | --- |
| `id` | Property name and metric ID, matching `[a-z][a-z0-9_]*`. |
| `label` | Display name. Defaults to the ID in words. |
| `from`, `value` | The source, and a JSON Pointer to the number in its output. Give both, or neither for a tally typed by hand. |
| `from`, `percent` | The same for a percent. It may be over 100. |
| `detail` | Up to two [details](#tally-details) for the line under the tally. Needs `from`. |
| `since` | First day tracked. Earlier days are never collected. |

Each `collect.sources` entry describes one command:

| Key | Meaning |
| --- | --- |
| `command` | Split into words and run without a shell. `{date}` becomes the day as `YYYY-MM-DD`; it is required and is the only substitution. |
| `require` | JSON Pointers and the exact values that must be present before any number from the output is trusted. |
| `timeout` | Seconds before the command is stopped. Defaults to 120. |

`collect.host` names the one machine that may write, compared with the host name
`bob vault-sync` prints. It is required once a tally has a source.

A tally is invalid when its ID repeats another tally or detail, a built-in metric,
or a `stats.metrics` entry, when daily notes already use that property (such as
`summary`), when it has both `value` and `percent`, when it names an unknown
source, or when it is past the sixth entry. An invalid detail makes its whole
tally invalid.

#### Details under a tally {#tally-details}

A detail explains its tally, as `44 queued · 2h 55m avg wait` explains `66%`. It is
a property and a metric of its own, named after its ID, but it is not one of the
six tallies. It uses its tally's `from` and `since`.

| Key | Meaning |
| --- | --- |
| `id` | Property name and metric ID. |
| `label` | The words after the value. Defaults to the ID in words. |
| `value` or `minutes` | JSON Pointer to a count, or to a count of minutes shown as `2h 55m`. |
| `per` | Show this detail divided by another count in the same `detail`. |

The note and the detail's own metric keep the total. Only the line divides.
`stats.hide` can hide that metric without changing the line.
A period adds up both sides first and then divides, using the days that have
both. The result is rounded to the nearest whole unit, and it is left out when
the divisor is zero or blank.

A `bob` from before percent tallies skips such an entry in reports with an
`invalid_number` warning, and its `bob stats collect` refuses the whole config.
Update the collecting host before you add one.

### Collection rules

- **Unknown is never zero.** Bob writes nothing when a command fails, times out,
  or prints something other than JSON. The same goes for a `require` value that
  does not match and a value that is not a whole number of zero or more. A real
  `0` is written.
- **Only finished days count.** Today is never collected, and a missing daily note
  is never created.
- **Gaps repair themselves.** Each run fills blanks in the last 7 finished days
  and counts the last 2 again, because late commits can still arrive. Older
  values stay as they are.
- **A tally and its details land together.** They come from one run. If one of them
  is unusable, none is written. If one is blank in the note, all of them are
  written again, so a new value never sits beside one from an earlier count.
- **Sources fail separately.** Each runs once per day it is needed for, and one
  failure does not stop another.
- **Your edits are kept.** Sources run before Bob takes the maintenance lock. Bob
  then rereads each note, changes only the property lines involved, and makes one
  commit, or none when nothing changed.
- **Bob owns collected properties.** The property panel shows them
  [read-only](props.md#ownership-roles). Tallies typed by hand stay editable.

`bob nightly` collects on the configured host. Its `daily tallies` step fails only
when a day is still blank after its second night, so one bad night is just a
warning. If a note arrives with the sync that follows the sources, the next
run fills it.

### `bob stats collect`

```text
bob stats collect [-b DIR] [-f human|json] [-n] [-r DAY|START..END] [-R]
```

Without options it does what the nightly step does.

| Option | Meaning |
| --- | --- |
| `-n`, `--dry-run` | Run the sources and show each value before and after, writing nothing. Allowed on any host, with a warning on the wrong one. |
| `-r`, `--range` | Fill blanks in one day or `START..END` instead. |
| `-R`, `--replace` | Count one day again and replace its values. Needs a one-day `--range`. |

A long range is written in groups of 14 days, each with its own commit. If a
backfill is interrupted, run it again and it fills only what is left.

Exit codes: 0 every wanted tally is present; 1 some are still blank or the write
failed; 2 usage or config error, or the wrong host.

`-f json` prints one line: `schema_version` (1), `ok`, `command`, `dry_run`,
`host`, `days`, `sources`, `blank`, `commits`, `warnings`, and `error` when a
write failed. Each entry in `days[].numbers[]` has `id`, `source`, `before`,
`after`, `reason`, and a `status`:

| Status | Meaning |
| --- | --- |
| `filled` | A blank now has a value. |
| `replaced` | A recount changed the value. |
| `unchanged` | A recount agreed with the note. |
| `kept` | The value already there stays. `reason` says why when a recount failed. |
| `blank` | Still unknown; see `reason`. |
| `no_note` | The day has no note. This does not count as blank. |

<a id="numbers-in-reports"></a>

### Tallies in reports

`bob stats show -f json` adds a top-level `numbers` list with the daily tallies
in that report, in config order:

```json
[
  { "id": "commits", "label": "Commits", "collected": true },
  { "id": "capacity", "label": "Capacity", "collected": true, "kind": "percent" }
]
```

`collected` is false for a tally typed by hand, and `kind` is left out for a
count. Values stay in the metric with the same ID. The list is left out when it
is empty.

A percent tally's metric has the unit `ratio`: 66% is `value: 6600`, `num: 66`,
`den: 100`. Each of its points adds what the chip draws:

```json
{
  "value": 6600, "display": "66%", "num": 66, "den": 100,
  "gauge": { "fill": 0.66, "step": 3 },
  "detail": [
    { "id": "agents_queued", "label": "queued", "value": 44, "display": "44", "quality": "ok" },
    { "id": "queue_minutes", "label": "avg wait", "value": 175, "display": "2h 55m", "quality": "ok" }
  ]
}
```

| Member | Meaning |
| --- | --- |
| `display` | The whole percent. Only exactly nothing reads `0%`, and only full or over reads `100%` or more. |
| `gauge` | `fill` from 0 to 1, and `step` from 0 (red, nearly full) to 9 (blue, nearly free), or `"full"`. Null without a value. |
| `detail` | The line for one day, in config order. A week, month, or quarter bucket has none; its days are in `daily_points`. |

A missing detail has a null `value` and `–`, with its own `quality`. Above 100%
the percent is the real one and `fill` stays at 1.

A day without a value is never zero. Its point has `quality: "missing"` and a
`reason`:

| Reason | When |
| --- | --- |
| `not collected yet` | A collected tally, today or yesterday: its night has not run. The point adds `pending: true`. |
| `not collected` | A collected tally on an older day. |
| `no daily note` | The day has no note, including yesterday. |

A pending day raises no warning and does not make a week, month, or quarter
bucket `partial`. Tallies typed by hand are never pending.

[Period reports](periods.md#daily-tallies-in-a-period) work out a period's value
each time they are read.

## Data model and quality

Every metric yields one value per date: an integer `value` (or `null`), an
optional ratio `num`/`den` in basis points, a quality, an optional non-ok
reason, and dimension parts (`area`, `root_parent`, `project`, `theme`,
`task_type`, `kind`, `note`, `tier`, `outcome`, `met`/`missed`, plus span
`gap_size` and `hour`). Pomodoro and task
metrics add `area`, `root_parent`, and `project` homes from the shared
resolver in [pomodoro-homes.md](pomodoro-homes.md), including a set
`[root:: X]` field (R11): task-metric `area` / `root_parent` / `project`
parts and `in:` / `exclude_in:` follow X's chain, while the `note` part
stays the file that holds the checkbox. `root_parent` is the
additive working-time grouping by root parent; every metric that carries
`area` and `project` parts also carries it, in grouped and prior points too,
with no `other` collapse.
The `theme` dimension splits a named session by task type, on the same `+` components as
the plan budget; catalog identity and hues are in
[task-types.md](task-types.md). Minutes-mode days also carry
`apportioned`, the share of each part that came
from sessions with two or more keys in that dimension.
The `task_type` dimension splits the same counted minutes by configured type
only: with a `types:` vocabulary every configured type with minutes gets its
own series, and sessions with no configured type fold into `@unnamed` (no
name, or `(unnamed)`) or `@other_names` (named, but label-only). Labels never
take a share. Classification follows the current vocabulary, so editing
`types:` reclassifies past periods. `task_type` carries no `apportioned`; its
off-clock mirror appears wherever `theme` has one, and every point satisfies
Σ `task_type` = value = Σ `root_parent`. Consumers never
recalculate a display string, summary, percentage, or delta — the report
carries them all.

The JSON report includes `theme_hues` beside `homes`, keyed by normalized
type key, for the type dimensions (`theme` and `task_type`) present in the report. Values use the
shared `ThemeRef` fields (`key`, `name`, `hue`, `hue_source`). Human output
adds a colored `■` before known type parts and a muted `□` for exempt types;
`NO_COLOR` keeps the existing text unchanged.

- `ok`: a real observed value (including a real zero, e.g. an empty
  Pomodoros section).
- `partial`: usable but incomplete (a clipped bucket mixing known and
  missing days). Closed Pomodoro minutes no longer fall back to a
  range estimate.
- `missing`: no value and no history claim (no daily note, no matching
  instance, a journal gap, an invalid field).
- `not_tracked`: before tracking began. Never a silent zero.

Quality precedence is `ok` < `partial` < `missing` < `not_tracked`: combining
inputs (formulas, grouped buckets) takes the worst.

**Since.** Dates before the effective start are `not_tracked`. An explicit
metric `since` wins; otherwise the start is inferred from the earliest
qualifying input (first `## Pomodoros` section, first valid task event date,
first checklist instance, first daily field, first journal event day); the
global `stats.since` is a floor above that. A metric with no input at all
never invents an ancient start. Formula starts are the latest dependency
start (every input must be tracked); literal-only formulas fall back to
explicit/global since, else the range start.

**Today is provisional.** The current day gets its own point with
`provisional: true`; summaries, prior windows, and grouped buckets never
include it. Day grouping still shows it as the trailing point. An unmet
provisional boolean point (`value: 0`) displays `not yet`; met points still
display `met`, and missing values remain `–`.

**Journal gaps.** `review_closed` is evaluated as a dependency even when
hidden or unselected, so a known closed-review day with no journaled event
in any tier from any host reports `null`/`missing` plus a `journal_gap`
warning — never a silent zero. PRE/POST-only days carry real events, so
Reviewed reads a real zero there. Before the journal started, days stay
`not_tracked` rather than flagging plugin gaps. If `review_closed` itself is
invalid, journal metrics report a `journal_limitation` instead.

**Health.** Each report carries `health.tasks` (`invalid_dates`,
`closed_without_date`, and `missing_created` when nonzero — every affected
task counts once per limitation, never once per metric or day),
`health.journal` (tracking start, malformed-line count, and per-host event
counts with the latest timestamp and day), and `health.homes` (in-window
`unlinked_minutes` / `unlinked_sessions` / additive `untracked_sessions` /
`unfiled_links` /
`ambiguous_links` / `unresolved_links`, plus global
`area_color_invalid` (an area or project `color:` that is neither a palette
hue nor grey; the note inherits) and hue-collision lists, additive
`note_offclock_invalid` / `note_offclock_ignored` lists (`{path, raw, key}`
for an invalid clock value — an area/project `offclock:` value that is not
`true`/`false`, or a malformed `offclock_types:` — or a clock key on a note
that is neither area nor project; `key` names `offclock` or `offclock_types`),
plus an additive `note_offclock_shadowed` list for dual-key notes whose
`offclock:` is ignored because `offclock_types:` decides, and additive
`root_field_invalid` / `root_field_not_root` lists keyed by
`(path, line)`), plus additive `open_past_pomodoros` (exact count of timed
open Pomodoros in the displayed window strictly before today) and
`open_past_pomodoro_rows` (`{date, path, line, time_range}`, at most 50,
ordered by date then line). The clock diagnostics add `off_clock_sessions` (deprecated
`untracked_sessions` stays equal to it during the compatibility window),
`unstamped_sessions`, `clock_conflicts`, `clock_drift`, `overlap_minutes`, and
an `overlaps` list of `{date, lines, minutes}` pairs (at most 50 entries
collected during the sweep, the 50 that sort first; the aggregate stays
exact when the list is capped). `date` is the earlier source note's ledger
date. Same-note pairs omit `paths`; a cross-note pair adds `paths` aligned
with `lines`, ordered by source date then line. Zero counts and empty
lists are omitted. Matching
`warning <message>  <code>` lines use `area_color_invalid`,
`note_offclock_invalid`, `note_offclock_ignored`, `note_offclock_shadowed`,
`area_hue_collision`, `root_field_invalid`,
`root_field_not_root`, `clock_conflict`, `clock_drift`, `clock_unstamped`, and
`clock_overlap`, and `open_past_pomodoro`, once each. `invalid_dates` counts a task
when created, done, or cancelled is malformed or future, or when scheduled
is malformed. A future `scheduled` date is ordinary planning data and does
not count. Daily-note field extraction skips task lines and ordered-list
task lines (`1. [ ] …`) so task fields never leak in as daily fields; quoted
lines are skipped the same way. YAML null frontmatter (`energy:`) is absent,
never the string `"null"`.

## Ranges, grouping, summaries, display

**Windows.** Presets yield N complete days ending yesterday plus the
separate provisional today point: `7d`, `4w`, every positive `Nd`/`Nw` /
`Nm` / `Ny`, and `all` (from the earliest effective start of the selected
metrics). Months convert to whole weeks with `ceil(N*52/12)` (`3m` = 91
days); years are `N*52` weeks (`1y` = 364). `offset: K` shifts the window
back `K*N` days and drops today. `prior` is the equal-length window right
before the current one and always resolves (it explains the delta);
`prior_points` are only filled on comparison requests. Explicit
`YYYY-MM-DD..YYYY-MM-DD` ranges clamp a future end to today and reject fully
future or inverted intervals with usage errors. Period ids (`2026-W45`,
`2026-Q4`, `2026`, or a vault-relative period-note path) resolve to their
calendar dates and use the same clamping and future-start checks. Their
`range.label` is the canonical id and `range.period` carries that id; ordinary
ranges omit `range.period`.

**Grouping.** `auto` picks day through 91 complete days, week through 371,
month beyond; it never picks quarter. Weeks start Monday (ISO year boundaries
included), months are calendar months, and `-g quarter` groups whole ISO
quarters of 13 weeks (Q4 includes W53 when present). Quarter buckets at clipped
edges carry `partial: true`; quarter grouping has no rolling median. Count,
minutes, and signed values sum; ratios pool `num`/`den` (periods never
average daily percentages); bools count met days as `N of M`, where M is
days with data. All-null buckets stay null. Week and month grouping keep
today as a separate final provisional point (date = end = today,
`rolling_median` null) whenever the window includes today; it is never
merged into a bucket. This applies to week, month, and quarter grouping.

**Summaries** always use raw complete daily values: the numeric headline is
the daily median (`/day` suffix), _except_ `net`, whose headline is the window
total (`stat: "total"`, suffix `total`), bool is met days over days with data
(`–` when that is 0 of 0), and ratios pool across days. Totals, means,
linearly interpolated `p25`/`p75` (index `(n-1)*p`, half-away rounding),
`days_with_data`, `days_met`, the prior headline, and a delta round it out.
`summary.p25`/`p75` stay daily even when the chart is grouped. Parts
summaries rank dimensions by total; only `note` collapses to top five plus
`other`. `theme`, `task_type`, `area`, `root_parent`, and `project` keep every
key (the note tree already bounds the homes dimensions). Rolling medians span 7 day points, 4 week
buckets, or 3
month buckets, with a 7-day / 3-week / 2-month lead-in so the first displayed
point can fill, need half the window in real observations, and stay `null`
for today.

**Chart band.** Each metric includes `chart: {group, p25, p75}`. Quartiles
reuse the summary helper but run over displayed, non-null, non-provisional
**bucket values** (the same units as the bars: daily values, weekly/monthly
sums, pooled ratio buckets, or bool met-day counts). Today and rolling
lead-in never enter the band. Day grouping therefore matches
`summary.p25`/`p75`; week and month bands differ and `chart.group` names
which. An all-null window serializes `p25`/`p75` as JSON `null`.

**Daily points.** Grouped reports add `daily_points` for the requested
display window only, in the same `SeriesPoint` shape with daily displays and
quality. They exclude rolling lead-in and prior days and include today once
when the window includes it. Day-grouped consumers use `points`;
`daily_points` is omitted so the payload is not duplicated.

**Checklist presentation.** Daily checklist points (never aggregated
buckets) carry `checklist_state`: `met` (every due chore met), `missed`
(any due chore unmet, including a partial ratio), `not_due`, `missing`, or
`not_tracked`. Quality, reason, and numeric value stay unchanged. Checklist
metrics also add `chores` over complete visible days: stable key, met-day
count, due-day count, and display `N of M days`, with the full roster (no
top-five truncation). Today is excluded. A chore absent on a known day is
not due; globally missing or untracked points stay out of those
denominators. The daily grid still uses each point's `met`/`missed` parts.

**Part display.** Points and `daily_points` add `parts_display` beside
numeric `parts` (same dimension/key shape). Each value uses the existing
parts formatter: minutes as `29m` / `4h 05m`, other units as the raw count
string. Empty maps are omitted.

**Display.** Minutes render `4h 05m` / `45m` / `0m`, counts plain, signed
values `−6` / `+9` / `0`, bools `met` / `missed`, ratios whole percentages,
null `–`. Deltas read `≈ same` within ±1% (and when a ratio difference
rounds to 0 pts), multipliers at ≥2× or ≤0.5×, `new` against a zero prior
(sign −1 when the current value is negative), `–` against a null prior,
`▼ 100%` for a drop to zero, percentage points for ratios, days for bools;
sign-crossing uses a raw amount. `net` instead reads shrinking/growing/flat
by total sign. The net label describes the window itself, not a comparison
against the prior period. Every other delta names the prior period in words. Parts summary
values use minutes formatting only when the metric unit is minutes.

**Typical day.** Every current-window point on a day-grouped `count` or
`minutes` metric carries an optional `typical` object: the median of the
seven days before D (D−7…D−1, selected by calendar date so a gap can never
shift it), needing at least 4 usable days. Real zeros count; `missing`,
`not_tracked`, and provisional days are skipped. The rule is the one shared
with rolling medians, so `typical(D)` always equals the prior day's
`rolling_median`. The object names its window (`start`, `end`), the
usable-day count (`days`), the median (`value`, `display`), and the words
the Day strip paints: a `relation` (`above` | `below` | `equal`) that is
`null` on today, on days with no value, and on short history, plus ready and
short sentence builders (`words`, `detail`). Bool, ratio, and signed
metrics, week/month points, `prior_points`, and `daily_points` never carry
it; human and CSV output are unchanged.

`all` with no history uses the same end convention as presets (end =
yesterday, zero days) and still includes today as provisional.

## Schema-1 contract

Reports serialize with `ok: true`, `schema_version: 1`, ISO dates, the range
(with prior metadata), the `clock` object, per-metric definitions/summaries/chart/points/parts/
warnings, health, global warnings, a top-level `homes` catalog keyed by
every home used in the report (`label`, `kind` project|area|bucket, `area`,
`subarea`, `path`, `hue`, `root_parent`; `project_label` on area-kind
entries; additive `hue_source`, and every referenced root
present even when only a leaf carries minutes),
and a top-level `sessions` array when the
report includes at least one pomodoro metric. Every report also carries
`gap_time` (complete-window hour, size, top-gap, and Gap Note phrase
breakdowns) and may
carry bounded `day_spans` plus `day_spans_truncated`. `homes.<key>.hue_source`
says where the entry's `hue` came from ([pomodoro-homes.md R8](pomodoro-homes.md#r8-area-hues)):
`color` (the nearest area or project `color:` slot), `muted` (that slot is
grey, so `hue` is `null` on purpose), or `hash` (no slot; the top-level area
stem hash). It is omitted for the `@unlinked` and `@unfiled` buckets and for an
arealess home with no slot, whose `hue` is `null` without a choice. The
catalog and `sessions` are omitted when empty. `sessions` lists every closed Pomodoro in the
display window (today included) in chronological order. Each element is
`{date, path, line, time_range, minutes, minutes_display, quality, name,
off_clock, homes}`: facts, not metric values, so types and filters do not
change them. They follow the request clock, carry real minutes, and add
`off_clock: true` only on off-clock rows; `homes` keeps deprecated
`untracked` beside `off_clock`. `homes` is the shared R9 object; its keys are in the catalog. On
the 2026-10-18 live vault, `bob stats -f json -r all` is 1,945,299 bytes
(1.90 MiB) with 1,093 session facts. Ratio points
add `num`/`den`, grouped points add `partial`, and day-grouped
`count`/`minutes` points in the current window add an optional `typical`
object (`start`, `end`, `days`, `value`, `display`, `relation`, `words`,
`detail`); it is absent on bool/ratio/signed metrics, on week/month points,
on `prior_points`, and on `daily_points`. Empty maps (`parts`,
`parts_summary`, `parts_display`, `apportioned`) and empty lists
(`daily_points`, `chores`) are omitted. `PartSummary` rows for `area`,
`root_parent`, and `project` add an optional `label` plus minutes-mode
`apportioned` / `apportioned_display`, with `root_parent` labels using the
bare catalog label. Points add an optional `apportioned` map,
`{dimension: {key: minutes}}`, omitted when empty.
`definition`, `limits`, `parameters`, `chart`, and `total` are always present
(total and chart quartiles may be JSON `null`). Optional fields that appear
when present: `since`, `reason`, `prior`, `delta`, `suffix`, `stat`,
`journal.since`, `missing_created`, `checklist_state`, `daily_points`,
`chores`, `parts_display`, `apportioned`, `label`, `project_label`,
`health.homes` lint lists, `typical`, `sessions`, `gap_time`,
`day_spans`, `day_spans_truncated`, `open_past_pomodoros`,
`open_past_pomodoro_rows`, and the
[clock breakdowns](#clock-breakdowns) (`clock_breakdown`,
`parts_clock_breakdown`, and `total_clock_breakdown`).

**Gap Time.** `gap_time` is clock-independent and present even when the
overview does not select `gaps`. It covers complete displayed days only
(today, prior, lead-in, and future days excluded):

- `by_hour`: exactly 24 ascending `{hour, tracked, gaps, coverage_bp,
  display}` entries. `hour` is 0–23. `tracked` is the union of timed
  sessions intersected with that hour across eligible days. Coverage's
  denominator is tracked + gaps inside each day's envelope, not 60 times
  the number of days; absent observations leave `coverage_bp` null and
  `display.coverage` `"–"`. `display` supplies `{tracked, gaps, coverage}`
  strings.
- `by_size`: four entries in order `under_15m` / `Under 15m`, `15m_to_1h`
  / `15m–1h`, `1h_to_3h` / `1–3h`, `3h_plus` / `3h+`, each
  `{key, label, minutes, count, display}`. Zero buckets are explicit.
  Sub-five-minute gaps count in totals and buckets.
- `top_gaps`: at most five `{date, start, end, minutes, display}`,
  largest first, ties by earlier date then start. ISO dates and `HH:MM`
  edges. Settled interior gaps only. When a gap has attached Gap Notes,
  `notes` repeats `segments[].notes` (`{at, text, line, start, end,
  minutes}`); the field is omitted when empty.
- `by_note`: the ten phrases with the most attributed minutes, followed by
  `{phrase: "unnoted", count, minutes}`. Phrase keys use Log Recall's NFC,
  lowercase, whitespace-collapsed normalization. `count` is the number of
  note slices for a phrase; `minutes` is the sum of each pin's owned slice.
  `unnoted` counts gaps with minutes that no note slice owns. Today's live
  tail and other partial days are excluded with the rest of the complete
  window summary.

`day_spans` uses the shared day-span writer. Day grouping includes days
with a span and includes today even in `not_started` when it lies in the
range. Coarser grouping emits today's block only. At most the newest 35
eligible blocks, chronological; `day_spans_truncated: true` when more
were eligible. Prior and lead-in days do not consume the allowance. The
cap never truncates metric or window computations. Session segments may
carry lead `root`, `type`, and root `hue`. CSV renders only metric
points: the existing header, empty clock on span rows, and no ribbons.

The top-level `clock` object describes the request lens and the displayed
window:

```json
{
  "value": "total",
  "label": "Total",
  "since": "2026-10-09",
  "options": [
    {"value": "worked", "label": "Worked", "description": "Closed Pomodoro minutes on the work clock.", "minutes": 42, "display": "42m"},
    {"value": "off-clock", "label": "Off-clock", "description": "Closed Pomodoro minutes off the clock.", "minutes": 60, "display": "1h 00m"},
    {"value": "total", "label": "Total", "description": "Closed session minutes on both clocks. The total sums session minutes and is not occupied or free time.", "minutes": 102, "display": "1h 42m"}
  ]
}
```

`value` and `label` name the lens; `since` is the Off-clock adoption date, or
`null`. The three options always appear in Worked, Off-clock, Total order
and give closed-session minutes for the displayed window (today's closed
sessions included, lead-in and running rows excluded), independent of the
selected metrics, their filters, hiding, and grouping. They are window
totals, distinct from the complete-day metric summaries. Pomodoro metrics add
`parameters.clock`, and their `points`, `daily_points`, prior points, and
`parts_summary` rows add a numeric `off_clock` sub-share as described under
[Clocks](#clocks), and the clock breakdowns below. The compatibility rules
are additive: `schema_version` stays 1, and clients that ignore the new keys
keep working.

Older schema-1 reports remain renderable: use `summary` quartiles only for
day grouping; omit an unavailable grouped band or calendar with a short
explanatory label; use numeric part text when `parts_display` is absent;
keep table access. Never fake daily history from grouped totals.

```json
{
  "ok": true,
  "schema_version": 1,
  "today": "2026-10-11",
  "range": {
    "offset": 0, "start": "2026-10-08", "end": "2026-10-10",
    "days": 3, "includes_today": true, "group": "day",
    "label": "Oct 8 – Oct 10",
    "prior": {"start": "2026-10-05", "end": "2026-10-07", "label": "Oct 5 – Oct 7"}
  },
  "metrics": [
    {
      "id": "habits", "label": "Habits", "kind": "checklist",
      "unit": "ratio", "direction": "up", "color": "green",
      "source": "derived", "origin": "builtin", "since": "2026-10-09",
      "definition": "#gtd #pre checklist chores met on D divided by chores due on D.",
      "limits": ["Renaming a chore changes its identity."],
      "parameters": {"measure": "ratio", "tags": ["gtd", "pre"]},
      "summary": {
        "headline": {"value": 2500, "display": "25%", "stat": "pooled"},
        "total": null, "mean": 2500, "p25": 1250, "p75": 3750,
        "days_with_data": 2, "days_met": null
      },
      "chart": {"group": "day", "p25": 1250, "p75": 3750},
      "points": [
        {"date": "2026-10-09", "end": "2026-10-09", "value": 0,
         "display": "0%", "quality": "ok", "provisional": false,
         "rolling_median": null, "num": 0, "den": 2,
         "parts": {"missed": {"journal": 1, "meditate": 1}},
         "parts_display": {"missed": {"journal": "1", "meditate": "1"}},
         "checklist_state": "missed"}
      ],
      "prior_points": [],
      "chores": [
        {"key": "journal", "met": 0, "due": 2, "display": "0 of 2 days"},
        {"key": "meditate", "met": 1, "due": 2, "display": "1 of 2 days"}
      ],
      "warnings": []
    }
  ],
  "health": {"journal": {"since": "2026-10-08", "malformed_lines": 1, "hosts": []},
             "tasks": {"invalid_dates": 1, "closed_without_date": 0, "missing_created": 1}},
  "warnings": []
}
```

A day-grouped minutes point adds `typical` (ready history shown here;
short history leaves `value` and `relation` `null` with `display` `"–"`):

```json
{
  "date": "2026-10-25",
  "end": "2026-10-25",
  "value": 205,
  "display": "3h 25m",
  "quality": "ok",
  "provisional": false,
  "rolling_median": 240,
  "typical": {
    "start": "2026-10-18",
    "end": "2026-10-24",
    "days": 7,
    "value": 250,
    "display": "4h 10m",
    "relation": "below",
    "words": "45m below the typical day of 4h 10m",
    "detail": "Typical day 4h 10m: median of Oct 18 – Oct 24 (7 of 7 days with data). This day is 45m below."
  }
}
```

**Errors** use a matching envelope (`ok: false`, `schema_version: 1`,
`error: {code, message}`). Vault I/O failures (unreadable vault) map to
CLI exit 1; configuration, request/unknown-metric, and non-Dataview
format failures map to exit 2. JSON errors print that envelope on
stdout; human and CSV errors print the message on stderr.

### Clock breakdowns

Bob also reports each Pomodoro value split into its worked and off-clock
sides, formatted by Bob, so a client never subtracts clocks, re-splits parts,
or formats a duration itself. Every split has one shape:

```json
"clock_breakdown": {
  "worked": {"value": 97, "display": "1h 37m"},
  "off_clock": {"value": 110, "display": "1h 50m"}
}
```

Both components use the metric's own unit (minutes for time metrics,
sessions for count metrics, with `display` formatted like the metric's other
values) and add up to the whole they split. The numeric `off_clock` fields
stay exactly as described under [Clocks](#clocks).

| Where | Key | Present when |
| --- | --- | --- |
| `points`, `daily_points`, `prior_points` | `clock_breakdown` | A Total point has a value: worked is the point's value minus its `off_clock` sub-share, and a valid zero reports two explicit zero components. A Worked point whose lens left out positive off-clock time: worked is the point's value and off-clock is the excluded amount. |
| Total points | `parts_clock_breakdown[dimension][key]` | The point has a value. It covers exactly the keys of `parts` (`theme`, `area`, `root_parent`, and `project`), and each pair adds up to that same part. |
| `parts_summary` rows | `clock_breakdown` | The metric is on the Total clock. |
| `summary` | `total_clock_breakdown` | Exactly the complete days behind `summary.total` (today's provisional day stays out). Total always reports it; Worked reports it only when off-clock time was left out. |

Points that are `not_tracked` or missing, Off-clock metrics, and metrics that
are not Pomodoro metrics (tasks, fields, checklists, journals, and formulas)
omit every breakdown key; a missing value is never read as zero off-clock
time. `summary.headline` is a median and is never decomposed. A metric pinned
with `clock:` splits by its own clock and its own filters, whatever the
request lens. Grouped buckets sum the breakdowns of their tracked days, so a
week or month that crosses the Off-clock adoption date splits only the days
Total tracks, and `daily_points` hold each day's own split. Total sums session
minutes and overlapping sessions count twice, so the components describe
recorded session time, never occupied or free time.

## `bob stats`

Daily workflow command after `ready`. Bare `bob stats` runs the flag-only
`overview` glance. Every member is read-only except
[`collect`](#bob-stats-collect), which has its own options and exit codes.

```text
bob stats [overview] [-b DIR] [-c] [-f human|json|csv] [-g auto|day|week|month] [-k CLOCK] [-o N] [-r RANGE]
bob stats show <METRIC>... | -a   [same options]
bob stats metrics [-b DIR] [-f human|json]
```

Options (alphabetical; every long option has a short alias):
`-a/--all` (show: every visible metric), `-b/--bob-dir`, `-c/--compare`
(include the prior period's points; human `show` draws its ticks),
`-f/--format`, `-g/--group`, `-h/--help`, `-k/--clock`
(`worked`|`off-clock`|`total`, default `worked`; `overview` and `show` only),
`-o/--offset`, `-r/--range`.

Environment: `BOB_CONFIG_FILE`, `BOB_DIR`, `BOB_NOW`, `NO_COLOR`.

Exit codes: 0 report; 1 vault I/O failure; 2 usage, unknown metric,
config error, or non-Dataview task format.

### Human output

Overview is a header, a sparkline table in each metric's 256-color hue
(orange 208, violet 141, green 36, blue 33, gray dim), today's
in-progress values, journal hosts, then `warning <message>  <code>`
lines. `·` marks null days; booleans use `●` met / `○` missed. Detail
(`bob stats show`) draws eighth-block columns, a hollow `▯` today
column, and a weekday × week grid for booleans. The boolean overview
sparkline uses `◌` for an unmet provisional today point. It prints every parts
dimension in a stable order: pomodoro `area`, `root parent`, `project`,
`theme`; tasks `kind`, `area`, `root parent`, `project`, `note`; span
`gap_size`, `hour`. Area,
root-parent, and project cells use catalog labels; under color they prefix a
`●` in the home's xterm hue (a dim `●` for a `muted` home), and buckets
render dim. The project line shows
the top five homes plus
`other`, with buckets always shown outside those five. The type line shows
the top five plus `other`. When apportioned
minutes are non-zero, a dim `split` line reports the share of project
minutes that came from sessions with several homes. Buckets render dim:
`@unlinked` and `@unfiled` stay dim. Reports with area or
project parts add the dim line `grouped by today's note tree · from Task Links`.
Metrics is a catalog table with a dim definition line per id.

Clocks add one dim line under the table (overview) or after the last metric
(show), built from the window totals in `clock.options`, and only when the
report has a Pomodoro metric:

- Worked: `◌ 1h 30m off-clock · bob stats -k off-clock`, only when the window
  holds off-clock time. `show` names its Pomodoro metric ids in the command.
- Off-clock: the overview header ends with `· off the clock`, labels read
  Off-clock, and a window without off-clock time says `No off-clock time in
  this window`.
- Total: `◌ 3h 30m total · 2h 00m worked + 1h 30m off-clock`. Detail
  summaries read `total 1h 32m over 3 days = 32m worked + 1h 00m off-clock`
  for the same days as the total, and part cells add `(◌ 1h 00m)` for the
  off-clock share.

Conflict, drift, unstamped, and overlap diagnostics appear once each as
ordinary `warning <message>  <code>` lines in every lens.

Plain text under `NO_COLOR` or a non-TTY (`Styler::detect()`) drops the
glyphs.

### CSV

Tidy rows `date,end,metric,value,display,quality,provisional,num,den,clock`
(empty `num`/`den` when not a ratio). `clock` is the last column: Pomodoro
rows carry their effective canonical clock (`worked`, `off-clock`, or
`total`) and every other metric — including `gaps` and `coverage` —
leaves it empty. Adding the column changed the
header, so consumers that pinned the old nine columns must tolerate a tenth.

### JSON

One line. Overview and show print the schema-1 report. `bob stats
metrics -f json` prints definitions and parameters without points. A collected
tally names its source in `parameters.collected_from`.

## Golden fixture and M-vector table

`tests/fixtures/stats/vault/` is a small hand-computed vault pinned to the
fixed clock Sunday 2026-10-11 noon and the explicit window
`2026-10-08..2026-10-11` (complete Oct 8–10, prior Oct 5–7, provisional
today Oct 11). Expected values below are derived by hand from the file
contents — never snapshotted from the implementation — and asserted field by
field in `src/native/stats/compute.rs`. Legend: plain numbers are `ok`;
`U` = `not_tracked`, `M` = `missing`, `G` = `missing` with `journal_gap`.

| # | Metric | Oct 8 | Oct 9 | Oct 10 | Today | What it proves |
| --- | --- | --- | --- | --- | --- | --- |
| M1 | worked | U | 32 | 0 | 10·prov | Odd 7m composite splits 4/3; empty section is a real zero |
| M2 | reviewed | 0 | G | 2, last-wins | 1·prov | Pre-only day is a real zero; duplicate keys count once |
| M3 | done | U | 5, ref 1 | 4, prj 1 | 1·prov | `^gtd`, recurring, and reopened rows never count; archive maps to source |
| M4 | created | 2 | 5 | 5 | 1·prov | Archived creation surfaces on Oct 7; `^prj` and `[-]` add Oct 10 |
| M5 | net | U | U | −1 shrinking | 0·prov | Nulls stay null before the latest dependency start; 5−4−2 |
| M6 | review_closed | U | met | met | not yet·prov | Today's POST TODO in `gtd_daily.md` is due and unmet |
| M7 | dropped | U | U | 2 | 0·prov | `[!]` and `[-]` CANCELLED rows with cancelled dates |
| M8 | habits | U | 0/2 missed | 1/2 met | 0/2·prov | Skipped Journal, late Meditate, deferred Stretch; ratios pool 25% |
| M9 | keep_rate | M, no denom | G | 1/2 → 50% | 1/1·prov | Keep share with pooled basis points |
| M10 | review_time | U | 0 | 0 | 0·prov | `in: [gtd]`; unlinked PLAN rows never match |
| M11 | sessions | U | 2 | 0 | 1·prov | Count mode counts rows once; parts still attribute PLAN |
| M12 | sase_time (custom pomodoro) | U | 3 | 0 | 10·prov | Custom type metric through the same path |
| M13 | ref_done (custom tasks) | U | 1 | 0 | 0·prov | `task_kind: ref` spelling with the `ref` part |
| M14 | habit_count (custom checklist) | U | 0 | 1 | 0·prov | Count measure returns chores met |
| M15 | energy (custom field) | 3 frontmatter | 5 inline | M absent | M·prov | `either` source precedence and fallback |
| M16 | all_reviewed (custom journal) | 1, pre tier | G | 2 | 1·prov | `tiers: all` sees PRE/POST answers; gaps apply to customs too |
| M17 | done_and_dropped (custom formula) | U | U | +6 | +1·prov | Signed display; dependency-order evaluation |

Fixture edge coverage beyond the table: the malformed `2026-02-30` created
date counts once in `health.tasks` (`invalid_dates: 1`); future scheduled
dates are valid planning data; the undated open task counts once as
`missing_created`; the reopened open-status row with a completion date
leaves Done; `gtd_daily.md` plus `done/gtd_daily_done.md` drive checklist
chores from any note; a second journal host (`hermes`) carries an earlier
duplicate key and one malformed line; repeated `compute` calls return
byte-identical JSON without touching vault or config; an independent
`[t:: Nm]` text scan sums to the Oct 9 worked total; month grouping pools
one clipped October bucket plus a separate provisional today point; the
default request reports 4 weeks, six overview metrics, and 29 day points.
Worked and done also assert hand-derived `typical` objects on every
displayed day — all short in this window (Oct 8 and 9 have no usable
history, Oct 10 has one day, today has two) — and bool `review_closed`
plus ratio `habits` points assert the `typical` key is absent, at both the
struct and the JSON level.

Writer vectors in `tests/fixtures/stats/review_answers.json` (R1–R24 plus
the `hosts` sanitizer vectors) pin the plugin outcome mapping, Card
after-line outcomes, host naming, and which recorded events contribute to
`reviewed`; navigation tests mirror the same cases. Reader vectors in
`tests/fixtures/stats/journal_reader_vectors.json` pin last-answer order
(instant, then path, then line — including when string order and instant
order disagree), duplicate keys, two hosts, malformed and truncated lines,
unknown outcomes/tiers, pre/post-only days, keep-then-done, gap days, and
pre-tracking dates.

## Clock fixture and C-vector table

The clock vectors reuse `tests/fixtures/stats/vault/` (its Oct 9 `MEET` row is
a bare closed span, so Off-clock adoption is Oct 9) and, for the busier
vectors, a temporary overlay that appends five rows and two tasks (`^off1`
tagged `#offclock`, `^on1` untagged) to the Oct 9 note. The clock is the same
Sunday 2026-10-11 noon and the window is `2026-10-08..2026-10-11`. Expected
values are derived from the file contents and asserted in
`src/native/stats/compute.rs` and `tests/cli/stats_clock.rs`.

| # | Subject | What it proves |
| --- | --- | --- |
| C1 | Fixture, three lenses | Oct 9 is 32 worked, 60 off-clock, 92 total; Oct 8 is `not_tracked` for Off-clock and Total; window options read 42m / 1h 00m / 1h 42m |
| C2 | Overlay, Oct 9 | Worked 97 (PLAN 25 + PLAN+SASE 7 + CONFLICT 20 + OVER 20 + LATE 25), Off-clock 110 (MEET 60 + EARLY 20 + SOLO 30), Total 207 with `off_clock` 110 |
| C3 | Overlay diagnostics | 3 off-clock sessions, 2 unstamped (MEET, SOLO), 1 conflict, 2 drift (LATE tagged, EARLY untagged), 15 overlap minutes (OVER over PLAN) in every lens |
| C4 | Overlay sessions | Worked lens lists 6 rows, Off-clock 3, Total 9; session minutes add up to the lens |
| C5 | Overlay Total parts | `area`, `root_parent`, `project`, and `theme` values sum to 207 and their `off_clock` sub-shares to 110 |
| C6 | Pinned metric | `family_time` (`clock: off-clock`) reads 110 with neutral direction in all three lenses; formulas `inner` (97) and `outer` stay put |
| C7 | Clean overlay | Without the `MEET` row the Worked report is the pre-clock report, `clock.since` is `null`, and Off-clock says `No off-clock time in this window` |
| C8 | Windows | Explicit ranges, presets, offsets, `all`, grouping, and `-c` keep Total = Worked + Off-clock everywhere Off-clock is tracked |
| C9 | Breakdowns | Oct 9 Total point splits into 97 worked and 110 off-clock; every Total part, `parts_summary` row, and complete-day total splits into the Worked and Off-clock lens values; Worked splits only where time was left out; pins, formulas, and the Off-clock lens carry no split |

## Homes fixture and H-vector table

`tests/fixtures/stats/homes_vault/` is a separate hand-computed vault for
derived Pomodoro homes. It leaves M1–M17 and `tests/fixtures/stats/vault/`
untouched. The clock is Saturday 2026-10-18 noon and the window is
`2026-10-15..2026-10-18` (complete Oct 15–17, provisional today Oct 18).
Expected values are derived by hand from the file contents and asserted in
`src/native/stats/homes.rs`. Home labels follow
[pomodoro-homes.md](pomodoro-homes.md): counted minutes C are the
type-selected shares, then R5 splits C so every dimension sums to the
metric total.

| # | Metric | What it proves |
| --- | --- | --- |
| H1 | worked total 167m | Complete-window minutes; today 15m is provisional |
| H2 | worked area | gtd 20, dev 90, job 7, @unlinked 35, @unfiled 15; sums to 167 |
| H3 | worked project | sase 30, sase_blog 50, gtd_daily 10, bob 10, dev 10, job 4, job_apply 3, @unlinked 35, @unfiled 15; sums to 167 |
| H4 | apportioned | sase 10 and job 4 from multi-home sessions; gtd area 10 from HACK |
| H5 | sessions | 8 closed rows; lead homes put 1 on sase, 1 on sase_blog, and 2 on @unlinked; their root-parent parts group 2 on sase and 2 on @unlinked |
| H6 | done | 7 completions; 2 on sase, 1 @unfiled; job area tasks use `job · area tasks` |
| H7 | sase_time | types:[SASE] counted C is 10m, then split onto sase/dev |
| H8 | health | 2 unlinked sessions / 35m, 1 unfiled link, hue collision gtd+body orange |
| H9 | sase_in | `in: [sase]` is 80m (blog 50 + HACK sase share 10 + PLAN+SASE 20); unlinked sessions never match |
| H10 | sase_blog_in | `in: [sase_blog]` is 50m on sase_blog — blog time measures on its own |
| H11 | exclude_sase | `exclude_in: [sase]` is 87m (167 − 80); unlinked 35m stays, plus 10m on gtd_daily |
| H12 | gtd_daily_in | `in: [gtd_daily]` is 10m on gtd_daily (the Oct 16 `[[#^gtd]]` session) |
| H13 | sessions | 9 closed rows in the window including today; facts ignore metric filters |
| H14 | sase_count_in | `measure: count`, `in: [sase]` keeps 3 complete-window sessions when any linked task matches |
| H15 | review_time / gtd_daily_count | Oct 14 work session splits 50m into 25m gtd_daily and 25m `bob`; the root-parent split is 25m gtd_daily and 25m `bob`; review_time (`in: [gtd]`) keeps both shares, 50m, because `bob` is a gtd project; the gtd_daily count keeps its one session |
| H16 | worked `root_parent` | sase 80 (blog 50 + sase 30), gtd_daily 10, bob 10, dev 10, job 4, job_apply 3, `@unlinked` 35, `@unfiled` 15; sums to 167 |
| H17 | worked `root_parent` with `root: true` on sase_blog | root_parent sase 30, sase_blog 50; area, project, and `in:` values unchanged |

Oct 14 adds the separate H15 check: an unnamed 50m work session links the
Oct 15 `^gtd` row (rooted at `gtd_daily`) and `bob`. Session names never
choose a home, so it splits into 25m gtd_daily and 25m bob.
Oct 15: unlinked PLAN 25m plus unlinked HACK 10m. Oct 16: BLOG 50m on
sase_blog, HACK 30m split bob/sase/dev, JOB 7m split 4/3,
MISC 15m on an article (@unfiled), PLAN+SASE 20m all on sase (type remainder
gives SASE 10m), unnamed 10m on gtd_daily via `[[#^gtd]]`. Oct 17 is an empty
Pomodoros section (real zero). Oct 18 (today) BLOG 15m is in `sessions` and
provisional on metrics. Repeated `compute` calls return byte-identical
JSON. H17 copies that fixture with `root: true` added to `sase_blog.md`.

The fixture's `^gtd` rows carry `[root:: gtd_daily]` except the Oct 18 row,
which stays unrooted for the `@unfiled` path; `gtd_daily.md` is an area under
`gtd`. The `plan.md` review anchor is gone with the retired buckets.

## Span fixture and S-vector table

`tests/fixtures/stats/span_vault/` is a separate hand-computed vault for
Gap Time. It leaves M1–M17 and `tests/fixtures/stats/vault/` untouched.
The clock is Monday 2026-11-30 noon and the window is
`2026-11-27..2026-11-30` (complete Nov 27–29, provisional today Nov 30).
Expected values are derived by hand from the file contents and asserted in
`src/native/stats/compute.rs` and `tests/cli/stats.rs`.

| # | Subject | What it proves |
| --- | --- | --- |
| S1 | Day A (Nov 28) | 08:00–09:00 worked plus 10:00–11:00 off-clock: span 180, tracked 120, gaps 60, coverage 6667 bp |
| S2 | Day B (Nov 29) | One 08:00–08:30 session: span/tracked 30, gaps 0. Pooled coverage is 150/210 = 7143 bp, not the mean of percentages |
| S3 | Empty heading (Nov 27) | First `## Pomodoros` heading with no timed rows is `missing` / `no timed Pomodoros` |
| S4 | Today | 08:00–09:00 closed at noon is an open gap; trailing minutes are excluded, the point is provisional, settled gaps stay 0 |
| S5 | Open past | Nov 29's leftover open row is counted exactly, sampled in `open_past_pomodoro_rows`, and warned once as `open_past_pomodoro`; Day B's span is unchanged |
| S6 | Clocks | `-k worked`, `-k off-clock`, and `-k total` produce identical span values and omit `parameters.clock` |
| S7 | Catalog | Built-ins append `gaps` then `coverage` after `sessions`; default overview stays the original six |
| S8 | `gap_time` | Hour 8 tracked 90, hour 9 gaps 60, `1h_to_3h` 60 / count 1, one top gap 09:00–10:00 on Nov 28 |
| S9 | `day_spans` | Three blocks (Nov 28–30); the SASE session carries `root: sase.md`; week grouping emits only today |
| S10 | CSV | Span rows leave the clock column empty; CSV has no ribbons |

Nov 27 is an empty Pomodoros section. Nov 28 links the SASE session to
`sase.md`. Nov 29 adds an open timed leftover at 14:00–15:00 that Gap Time
leaves out. Today is a one-hour closed session with a live open gap at noon.
Repeated `compute` calls on the golden vault stay byte-identical aside from
the additive Gap Time fields.

## Limitations

- Reopened tasks leave Done (only the current status type counts).
- Deleted tasks disappear from Created (history is read from live files).
- Keep imports retain their Keep date as `created`.
- Renaming a chore starts a new chore identity (history does not follow).
- Dates cannot reconstruct missing history: undatable or cancelled
  checklist instances report a `checklist_limitation`, never invented
  intervals.
- Grouped points cover complete days only; the provisional today point
  appears as a separate final point and never pools into a week/month bucket.
- Rolling medians need half a window of real observations, so short windows
  report `null` medians.
- The `^gtd` exclusion applies to the canonical daily note's own `^gtd` row
  (including archived rows mapped back to it).
- Until the first counted `]s` answer, `.bob/stats/review/` does not
  exist and Reviewed / Keep rate stay `not_tracked` ("no review answers
  have been recorded") rather than a silent zero. On 2026-10-11 that was
  still true on apollo, athena, and the MacBook.
- A live-vault snapshot on 2026-10-11 reported
  `health.tasks.invalid_dates: 1`, `closed_without_date: 230`, and
  `missing_created: 647`. Those counts are vault data quality, not
  engine errors; they do not change the headline metrics.
- Total sums session minutes and may overlap; overlap is reported, never
  subtracted. It is not occupied or free time.
- Off-clock history before the first off-clock session is `not_tracked`, so
  Off-clock and Total start later than Worked on a vault that adopted the
  clock mid-history.
- Gap Time is absence of recorded sessions, not evidence of idleness.
  Geometry unions both clocks and is independent of the stats clock lens;
  overlapping intervals count once. `[t::]` / `[off::]` credit totals can
  disagree with occupied minutes. A trailing open gap on today is excluded
  from settled gaps and coverage. Time a previous day's row carries past
  midnight is not part of today. Ledger wall-clock times follow the written
  HH:MM; daylight-saving transitions are a two-days-a-year limitation
  (ambiguous local times take the earlier offset; a spring-forward hole
  labels the naive wall clock as UTC).
- Release-mode `bob stats` on this vault is about 340–370 ms, above the
  original ≤300 ms target. See [Performance](#performance).

## Later and rejected

Later (documented, not built): end-of-day lane sizes and walk-due-at-start
(needs a nightly `snapshot` kind recorded by `bob nightly`); plan
follow-through; manual metrics (energy, sleep, exercise — already supported
by the `field` kind, none ship enabled); an approximate review backfill from
vault git history (the journal starts clean and shows "Tracking since …").

Rejected: stamp counts, productivity scores, tasks per hour, automated
"insights", streak counters, words/lines, time in Obsidian.

Commits were on this list until December 2026. They are now allowed as a
[daily tally](#daily-tallies), shown as a plain count with no goal or score.

## Performance

One vault pass feeds every metric; only `.bob/stats/review/*.jsonl` is read
besides Markdown. An opt-in parity test
(`BOB_STATS_REAL_VAULT_PARITY=1` with `BOB_NOW`, vault from `BOB_DIR` or
`~/bob`) re-checks sessions, worked, done, created, and dropped against
independent line-regex oracles on every live run and also runs
`bob stats show worked -c -f json`. On 2026-10-11 it reconciled
`done` Oct 10 exactly (engine 37 = Dataview 45 − 7 recurring − 1 daily
`^gtd` row).

### Index implement measurement (2026-10-27)

The original target is ≤300 ms for the single-pass index. Sequential
baseline and the retained improvement were built in release mode from
source `6dea0058` and measured against the read-only live vault with
`BOB_NOW='2026-10-11 12:00:00'`, `NO_COLOR=1`, and `BOB_DIR=~/bob`.
Overview is `bob stats -f json`. All metrics is
`bob stats show -a -f json -r 4w`; `bob stats -f json -r 4w` is overview
with a range, not all metrics. The first run is shown separately; each
warm result is the median of nine interleaved runs. Temporary
`Instant` stage counters split the index from remaining compute; they
were removed from production before correctness checks.

The sequential baseline executable SHA-256 is
`2d77c64f8614657bbeb2cd828721f60c5a8885a9f73b924fd5338d0341e913a2`.
The retained improvement — order-preserving parallel per-file parse
plus a shared per-note session scan — is
`586de4571bc285a18ff4ae78fc4f1f791bae9a7de92027828765cfba6b1012d6`.
Athena load averages were 12.51 / 13.51 / 14.10 before and
12.52 / 13.48 / 14.08 after. Apollo load averages were
13.13 / 14.70 / 12.53 before and 13.62 / 14.71 / 12.58 after.

| Host / command | Sequential index (min–max) | Sequential wall | Parallel index (min–max) | Parallel wall | Parallel files_ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Athena · overview | 168.70 (164.66–173.67) | 219.01 | 56.35 (55.52–64.31) | 114.35 | 19.77 |
| Athena · all metrics, 4w | 168.05 (164.92–172.74) | 234.84 | 59.65 (56.56–69.78) | 137.51 | 22.69 |
| Apollo · overview | 395.10 (335.57–463.70) | 499.16 | 169.40 (150.21–196.16) | 293.33 | 67.79 |
| Apollo · all metrics, 4w | 432.04 (404.09–502.56) | 580.57 | 187.09 (172.92–205.25) | 333.83 | 75.97 |

Both hosts meet the 300 ms index target. Apollo all-metrics wall time
stays around 334 ms because remaining compute sits outside the index;
the target is the index, not wall time. Sequential Apollo index was
CPU-heavy parse (Tasks 169.83–179.00 ms, daily 107.28–119.26 ms), not
irreducible I/O (reads 41.44–49.14 ms). Sharing the per-note session
scan did not move Apollo on its own; order-preserving parallel
per-file parse is the measured win. The shared scan stays as
behavior-preserving reuse on the daily-note path.

JSON baseline / final / baseline brackets were byte-identical:

| Input | Bytes | SHA-256 |
| --- | ---: | --- |
| Live overview (`bob stats -f json`) | 246,785 | `950b733fbb9de4894e407671d6a8f4c4ea4d13ec7257d26e11b450a840ec41bd` |
| Live worked comparison (`bob stats show worked -c -f json`) | 161,011 | `3b9ad19d62a7064bd1ab0dd5ef5b7398a28ee542a5b02cdbdb7c576cea095c72` |
| Live all metrics, 4w (`bob stats show -a -f json -r 4w`) | 332,396 | `d19e07796808709d25ad998f35887f7af7b8586cd933bdbdbe56245b7f9efce3` |
| Stable fixture all metrics, 4w (`bob stats show -a -f json -r 4w`) | 119,672 | `43132814e3f399e9eb266a31ac4927de05f982dd94b16b208db3a3e233467ae5` |

These hashes differ from the earlier `4a43170b` closeout as the live
vault changed; each bracket in this pass is stable.

### Prior closeout measurement (2026-10-27)

The unchanged release source at `b4a5850d` was built on Athena and measured
against the read-only live vault with `BOB_NOW='2026-10-11 12:00:00'`,
`NO_COLOR=1`, and `BOB_DIR=~/bob`. The first run is shown separately; each
warm result is the median of nine runs. Athena's load averages at collection
were 44.5 / 39.3 / 32.5. At that timing capture, both commands returned the
same 246,785-byte JSON and SHA-256
`db224db9ba66d3085b73e9918d5d1a04e707bd91be80d9a2c0bb1102954f44ca` on every
run. A later closeout parity bracket returned the hashes listed below; its
baseline-before, final, and baseline-after outputs matched for every input.
The second Athena row used `bob stats -f json -r 4w` (overview with a
range), not `bob stats show -a -f json -r 4w`.

| Host / command | Initial | Warm median | Warm min–max |
| --- | ---: | ---: | ---: |
| Athena · `bob stats -f json` | 264.51 ms | 228.09 ms | 218.23–240.50 ms |
| Athena · `bob stats -f json -r 4w` (overview with range) | 277.16 ms | 237.85 ms | 225.61–261.24 ms |

Temporary release-only `Instant` counters split the index and compute stages;
the instrumentation was removed before correctness checks. Each cell below is
the median of five profiled runs. The measured 5,354 Markdown files were read
once in sorted order. Stage totals are aggregate timings and expose no note
contents.

| Stage | Overview JSON | Overview with `-r 4w` |
| --- | ---: | ---: |
| Settings read | 0.11 ms | 0.10 ms |
| Directory walk | 6.92 ms | 7.10 ms |
| Parallel Markdown reads | 14.79 ms | 13.74 ms |
| Note index construction | 9.48 ms | 13.15 ms |
| Shared Tasks parsing | 76.65 ms | 81.14 ms |
| Task and archive projection | 4.19 ms | 4.37 ms |
| Daily ledger and field scans | 46.73 ms | 50.32 ms |
| Parent-link scan | 10.67 ms | 11.06 ms |
| Parent resolution | 1.52 ms | 1.63 ms |
| Journal read | 2.64 ms | 2.66 ms |
| **Index pass** | **178.73 ms** | **190.89 ms** |
| Remaining compute and report | 34.37 ms | 33.13 ms |
| Profiled command wall time | 243.03 ms | 256.85 ms |

The per-task archive-to-source conversion is about 4 ms for the whole vault.
That pass's unmodified Athena index was already below 300 ms. Apollo was
reachable on the same Linux x86_64 architecture. A repeated interleaved run
on 2026-10-27 used temporary baseline and final copies (source `b4a5850d`,
SHA-256
`05c2d41622b13b454eba317385dbc39931c9f1e1c48a8e029a47129a1f52b3db`) against
Apollo's read-only `~/bob`, with the same clock and environment. Each command
had one initial run and nine warm runs; execution order alternated between
baseline/final and final/baseline. Load averages were 5.5 / 7.6 / 10.4 before
and 5.2 / 7.4 / 10.3 after. Every run returned the same 246,785-byte JSON
with SHA-256
`a388d3916bd835c938e00d2c370e92297a4916468df574b3955582837ae81358` for each
binary. The second Apollo row is also overview with a range, not all metrics.
Identical baseline/final executable hashes show that pass retained no
optimization.

| Apollo command | Baseline initial / warm median (min–max; n=9) | Final-copy initial / warm median (min–max; n=9) |
| --- | ---: | ---: |
| `bob stats -f json` | 666.05 / 345.99 ms (320.13–435.31) | 427.37 / 345.16 ms (310.21–384.05) |
| `bob stats -f json -r 4w` (overview with range) | 367.47 / 349.24 ms (307.65–478.03) | 327.42 / 333.67 ms (303.16–422.46) |

Raw baseline/final JSON comparisons were bracketed by repeated baseline runs
on Athena. All three outputs matched for each input:

| Input | Bytes | SHA-256 |
| --- | ---: | --- |
| Live overview (`bob stats -f json`) | 246,785 | `a388d3916bd835c938e00d2c370e92297a4916468df574b3955582837ae81358` |
| Live worked comparison (`bob stats show worked -c -f json`) | 161,011 | `06c3cf8f561707a76c7c05e4f158a172897ad9e5ce106474c292a1125ed6c584` |
| Live all metrics, 4w (`bob stats show -a -f json -r 4w`) | 332,396 | `992df6218c91e9327c37ea2b31e756e71627a6681cf0eca84e9de53d22b44383` |
| Stable fixture all metrics, 4w (`bob stats show -a -f json -r 4w`) | 119,672 | `43132814e3f399e9eb266a31ac4927de05f982dd94b16b208db3a3e233467ae5` |

The later October 27 closeout hashes differ from the timing capture as the live
vault changed. Each Athena baseline-before/rebuilt-release/baseline-after
bracket is stable and byte-identical. The preserved baseline, rebuilt release
executable, and final copy all have identical SHA-256
`05c2d41622b13b454eba317385dbc39931c9f1e1c48a8e029a47129a1f52b3db`. The
implement measurement above supersedes this pass for the 300 ms index
budget.

### Historical rollout measurement (2026-10-11)

This earlier measurement (apollo, live `~/bob`, HEAD `efc5593`,
`BOB_NOW=2026-10-11 12:00:00`, `NO_COLOR=1`, release binary):

| Path | Time |
| --- | --- |
| Engine 7-day five-metric `compute` (parity test) | 371 ms |
| `bob stats` (human overview) | 340 ms |
| `bob stats -f json` (stdout `.ok` true) | 370 ms |
| `bob stats show worked -c` | 360 ms (CLI parity test 350 ms) |
| `bob stats metrics` | 340 ms |
| `bob stats -f csv` | 360 ms |

At that rollout, CLI wall time was within ~20 ms of the engine pass. Earlier
debug-test numbers (~2.4 s) and a landing-fixes 573 ms read were measurement
artifacts; the land-agent release figure at `f9324da` was 365–378 ms
and matches this rollout. The original ≤300 ms target is not met on
that host's reported full-command wall time in this historical run. The
October 27 implement measurement above supersedes it for the current
budget: both Athena and Apollo indexes are below 300 ms.

Homes-parts measurement (athena, live `~/bob`, this checkout,
`BOB_NOW=2026-10-18T12:00:00`, `NO_COLOR=1`, release
`bob stats -f json -r 4w`, nine runs after one warmup, Python
`perf_counter`):

| Path | Time |
| --- | --- |
| Before (4w JSON baseline) | 174 ms (plan); 168 ms median on this host |
| Homes-parts after (median / min / max) | 200 ms / 193 ms / 209 ms |
| Stats-drilldown final release check (median / min / max) | 182.2 ms / 178.5 ms / 188.1 ms |

The final stats-drilldown median is 4.7% above the 174 ms plan baseline,
within its 15% budget (200.1 ms). The measured 4-week JSON is 220,827 bytes.
The same clock's `-r all` JSON is 1,945,299 bytes (1.90 MiB; 1,093
closed sessions).

Root-parent measurement (athena, live `~/bob`, this checkout,
`BOB_NOW=2026-10-18T12:00:00`, `NO_COLOR=1`, release
`bob stats -f json -r 4w`, nine runs after one warmup, Python
`perf_counter`):

| Path | Time |
| --- | --- |
| Before (clean base, median / min / max) | 179.1 ms / 171.9 ms / 188.6 ms |
| Root-parent after (median / min / max) | 177.5 ms / 170.4 ms / 181.4 ms |

The after median is 0.9% below the before median, within the 10% budget.
The measured 4-week JSON is 82,632 bytes on this vault window.

Typical-day measurement (athena, live `~/bob`, this checkout,
real clock 2026-10-26, `NO_COLOR=1`, release
`bob stats -f json -r 4w`, nine runs after one warmup, Python
`perf_counter`):

| Path | Time |
| --- | --- |
| Before (clean base, median / min / max) | 233.7 ms / 219.8 ms / 277.1 ms |
| Typical-day after (median / min / max) | 217.3 ms / 212.0 ms / 218.7 ms |

The after median is 7% below the before median (run-to-run noise either
way), within the 10% budget. The measured 4-week JSON grows from 291,466
to 320,133 bytes (+9.8%) for the additive `typical` objects.

## Obsidian Stats block

The `bob-stats` code block on `dash_stats.md` reads the same schema-1
report as `bob stats`. Open it from the dashboard STATS chip or the
Open Stats command; the page contract is in
[dashboard.md](dashboard.md#child-pages). The block keeps metric values,
labels, quality, definitions, and formatted parts from Bob; the plugin
only lays them out and manages the current view.

On desktop the block finds `bob` by checking `stats.bob_path` in
`~/.config/bob/config.yml` first (`~/` is expanded), then
`~/.cargo/bin/bob`, `~/.local/bin/bob`, `/opt/homebrew/bin/bob`, and
`/usr/local/bin/bob`, then `bob` on PATH. GUI Obsidian on macOS does not
inherit the shell PATH, which is why the fixed locations are tried first.
The error card lists exactly the paths that were tried.

The header carries a report-driven Worked, Off-clock, and Total clock chooser under the range chips: one
checked native radio per `report.clock.options` (`●` Worked, `◌` Off-clock, `◐` Total), with arrows wrapping
and selecting, `Space` activating, and focus surviving fetch and repaint. `c` cycles the supported clocks from
the dash surface (ignored while a native radio owns focus). The choice is remembered per device and restored
after the Worked bootstrap; clockless or no-adoption reports hide the control and stay on Worked without erasing
the saved preference. Switching keeps range, offset, compare, focus, and a still-valid pin, fetches with `-k`
only for Off-clock or Total, and prefetches the other two lenses when idle. Off-clock and Total use the report's
neutral direction and words, Total sums session minutes so overlapping sessions count twice and is never occupied
or free time, and pinned days and buckets keep their span with Roots selected.

Off-clock time renders as a dashed outline in the item's hue. Tiles, sparklines, focus-chart bars, root rows, type rows, mini bars, panel bars, and session rows all follow the same rule: Worked stays solid, Off-clock is dashed, and under Total a solid worked span ends in a dashed off-clock tail. The spoken Total sentence reads `<display> Total · <worked.display> worked · <off-clock.display> off-clock` (for example `1h 05m Total · 50m worked · 15m off-clock`), and a Worked window with off-clock time left out reads `<display> Worked · <off-clock.display> off-clock excluded`. An Off-clock window with no off-clock time in range shows `No off-clock time in this window` in place of the focus chart; this is distinct from pre-adoption `not_tracked`, which still reads `Not tracked yet` or `Tracking since <date>`.

The focus chart groups its bars by the report's selected day, week, or month bucket.
Its legend names that grouping and, when supplied, the 25th–75th percentile range for
those displayed buckets. The rolling-median line uses Bob's supplied daily rolling
median. Optional prior-period ticks align by elapsed position across the two windows.
Today is outlined as provisional; partial buckets, missing observations, and the
tracking start are labeled separately. Metric colors identify the selected series while
labels and values use Obsidian text colors.

The context panel follows the focused metric family:

- Pomodoro metrics open on **Where the time went**, grouped by root parent by
  default, with **Types** one click away. The root bar reuses the area-bar component
  and is fed root rows in the same order as the Day strip's root-parent bar (area hue-slot
  order, then label, then muted roots in gray, with buckets last in gray), with those
  same distinct root colours; root rows and their sub-project leaves match them and area headers keep
  the area hue; its `aria-label` reads
  `Root parent split: …`. Groups rank by area total from `area` parts. Each group
  shows its header row (dot, area link, `value · share`, `sessions N`), then up to 3
  root rows plus `N more` / `Show fewer`. The area's own root reads
  `<area> · area tasks` from the catalog's `project_label`. Root rows carry a label
  link, `value · share`, the apportioned mini bar, `sessions N` (sessions with any
  part whose catalog `root_parent` is this root), and fix-it copy for buckets.
  Multi-home minutes use a lighter tint for the apportioned share. A project root
  with at least one other leaf in the span offers a quiet `▸ N sub-projects` toggle
  (N excludes the root itself); expanded leaf rows come from `project` parts whose
  catalog `root_parent` is the root, ranked by value, each with a label link, a
  value, and a mini bar scaled to the root's value, and the root's own leaf reads
  `<root> · own tasks`. The toggle state is `homeSubsExpanded[root]` with focus key
  `panel-home-subs-<key>`, collapsed by default. `@unlinked` and `@unfiled` render
  as their header row plus fix-it copy only, never repeating themselves as a child
  row. The footer reads
  `▒ split from sessions with several root parents · grouped by today's note tree · from Task Links`.
  Opening the dash with a day pinned (`openStatsForDay({ panel: "homes" })`) selects
  the Root parents view, even right after a Types visit. `openStatsForDay({ panel:
  "themes" })` selects the Types view. Reports without
  `parts_summary.root_parent` fall back to the old `Areas & projects` leaf grouping
  with an `Update bob to group by root parent.` hint; a stale
  `homesView === "areas"` maps to `roots`.
- **Types** remains one click away and shows the supplied type breakdown. Type
  bars and names come from the report's `theme_hues`. The list shows the top 8
  rows by value plus a quiet `N more` / `Show fewer` toggle (focus key
  `panel-theme-more`, state `themeRowsExpanded`). Reports that still carry an
  `other` bucket (older bob) render the supplied list as before, without the
  cap. Reports without `root_parent` parts default to Types and show an
  update-bob hint. Reports without the additive `sessions` list omit session
  drill-down controls.
- Root rows open their home note; Ctrl/Cmd opens a new leaf. Pomodoro rows can
  expand contributing sessions (newest first, 20 initially) with date, time range,
  duration, authored name, and home shares; selecting a session opens its daily note at
  the ledger line. Pinning a day or bucket switches the table and title to that supplied
  span. Count metrics use the same groups without color tint.
- Task metrics show the Created, Done, Dropped, and Net flow series when those metrics
  are present, followed by the focused task metric's `<Label> by root parent` counts
  with the same grouping and no bar.
- Review metrics show supplied answers by tier and outcome; Keep rate also shows its
  90% reference line and the review-time context.
- Checklist metrics show a daily state calendar and, when supplied, the full chore
  summary/grid. Filled cells mean met, outlined cells mean missed, blank cells mean not
  due, and crossed cells mean missing or not tracked.
- Span metrics (`gaps`, `coverage`) keep the supplied headline, color, and
  direction on the tiles (`coverage` green/up pooled, `gaps` gray/down median).
  The focus chart is a minutes-axis span bar: bar height is that day's span
  (`den`), solid tracked (`num`) sits below, and gap time is the bare remainder
  above. Short 100% days stay short. Coverage is Bob's pooled `num`/`den`, never
  a mean of daily percentages. Missing denominators hatch; a gaps value is never
  used as height. The chart skips ratio bands, rolling medians, prior ticks, and
  clock splits: span geometry is clock-blind and shares the Worked fetch. Hover
  names span, tracked, gaps, and coverage. The **Gap time** family under the
  chart shows the selected day's ranked gaps, today's open-gap copy (when
  `fill` is nonempty, via `copyChips.copy`), warnings, and overlap, plus the
  parent window's size buckets, 24 hour cells, and largest gaps. Window panels
  keep the parent `gap_time` even when a day is pinned. A selected day missing
  from a truncated or grouped `day_spans` list fetches `D..D` on the Worked
  clock once and caches the block on the view. Older reports without
  `gap_time`/`day_spans` never probe. A 60-second tick advances only today's
  open-gap copy from `as_of`; settled totals stay authoritative. Opt the tiles
  onto the glance with `overview: [worked, gaps, coverage, done]`.

The **Focus metric** selector includes every metric returned in the report, even when a
metric is not in the overview tiles. Selecting a tile or metric keeps the chart and its
family panel together. Range chips select a window; the previous/next controls move
through windows, **vs prior** requests the comparison series, **Custom…** selects
inclusive dates, and **Table** toggles the point table. These view-only changes reuse the
report already loaded for that selection. A range, offset, or comparison change loads
the corresponding report.

Hovering or focusing a chart column displays its value, date or bucket span, quality,
and top parts. Click or Enter pins the day; the separate **Open daily note** control
opens the selected existing day, and Ctrl/Cmd activation opens it in a new leaf. For a
week or month bar, the tooltip continues to describe the whole bucket. The day selector
under Day detail chooses a supplied daily point inside that bucket; grouped totals are
never presented as daily values. Left/Right moves the daily cursor, j/k changes the
focused metric, h/l shifts the window, t toggles the table, and Esc clears the pin or
closes the definition panel. Inputs and native controls keep their normal key behavior.

**Definition** discloses the metric's report-provided definition, unit, source, tracking
start, and limits. No definition or metric value is reconstructed by the renderer.

### Window bars

Two Day-strip-style working-time bars sit in a `.bob-stats-lanes` group between
`.bob-stats-header` (whose last line is the window label) and `.bob-stats-tiles`.
They have no card, border, or background. The roots lane comes first and the
types lane second; both always show when their data exists, with no lane
switch. Each lane is one legend row over one **6 px** fully rounded bar.
A 2 px gap of page background separates segments, never track colour.
Neighbouring **gray** segments, and neighbouring **unattributed** segments,
join with no gap. Every positive segment keeps `min-width: 2px`. Spacing is
the legend row, the bar `0.4em` below it, the next lane `0.7em` below that
bar, and group margin about `0.7rem 0 0.2rem`. Legend type matches the Day
strip: `0.85em`, muted labels, `--text-normal` tabular values.

The source is the `worked` metric's `parts_summary` from the report already
loaded for the page. That data covers the **complete days** of the selected
window: `summarize_parts` skips the provisional today, and so do the tiles.
A pinned day or bucket never changes the bars; the "Where the time went"
panel keeps following the pin. Roots use `parts_summary.root_parent`. A
report without it but with `parts_summary.area` (older bob) falls back to
areas, and the copy then says `Time by area`. Types use
`parts_summary.theme`. Bob owns every value: labels, `display`, `share`, the
total, and hues all come from the report. The plugin only orders, colours,
and lays out. It never sums daily parts and never formats minutes itself.

**Roots** come from `statsPanelHomeRows(worked, report, dimension, null)`
(positive values only), ordered by `statsPanelHomeAreaRows` (area hue-slot
order, then label, then muted roots, with buckets last) and coloured by
`statsPanelDistinctHues`,
so the top bar and the panel's root bar always agree. **types** follow the
Day strip type-lane rule. Identity comes from `statsThemeRef` (report
`theme_hues`, else the plugin's `pomodoroThemeHueFor`). Coloured types are
ordered by minutes descending, then label. Gray types (exempt,
unconfigured) follow, by minutes. Then comes `other` (older bob only), and
`(unnamed)` is last. Among coloured types that share a hue, shades are
assigned by case-insensitive label, then key; their position remains ordered
by minutes. The first gets the exact hue, the second gets 65%, and later ones
42%. The exact keys
`other` and `(unnamed)` are always gray, even when `theme_hues` carries an
entry for them.

Every segment has `tone` = `hue` | `gray` | `none`. `none` is time bob
cannot attribute in that dimension (`@unlinked`, `@unfiled`, and
`(unnamed)`): a fine diagonal hatch in `--text-faint` over a faint base,
and a hollow legend mark. `gray` is the existing muted fill:
exempt PLAN, unconfigured types, types named after a grey area, `other`,
and roots whose catalog `hue_source` is `muted`.

The legend uses `bob-day-strip-legend` markup and the Day strip fitter.
Items appear in bar order, the lowest-ranked items drop first, one `+N`
counter replaces them, and the legend switches to names-only mode when that
names more items. Legend items never shrink or ellipsize. Roots legend
labels use the Day strip `legendLabel` rule: the bare catalog label,
and the full label for case-insensitive collisions. Tooltips and accessible text use full
labels. Item and segment titles read `<label> · <display> · <share>`.
Unconfigured types append ` · not in your types`. Each legend item shows
bob's `display` (window time). The right end of the first shown lane row
holds the clock-aware meta text from `statsWindowLanesModel` and
`statsPanelClockText` / `statsPanelClockName` in faint tabular text that wraps
only at its `·` separators: Total reads `<display> Total · <worked.display> worked · <off-clock.display> off-clock`, Worked with off-clock time left out reads `<display> Worked · <off-clock.display> off-clock excluded`, and anything else reads `<display> <ClockName>` (for example `1h 05m Worked`). Its title is `<metricLabel> <range.label>`, and when `range.includes_today` the title adds `· complete days; today is not included`.

Each lane's legend is a keyboard stop: `span role="button" tabindex="0"`,
`data-stats-focus-key="lanes-roots"` / `"lanes-themes"`, activated by Enter
or Space (`preventDefault`). The bar is a mouse-only second target with
`aria-hidden` and no tabindex. Activation sets `state.focus = "worked"`,
`state.homesView` to `"roots"` (or `"areas"` on an older bob) or
`"themes"`, clears `state.pinnedDay` and `state.pinnedBucket`, sets
`state.revealPanel = "homes"`, and calls `statsRenderLocally` with the
matching panel view toggle, making no fetch. Pointer over a segment or
legend item marks that key hot on its lane: other segments fade to about
0.28 opacity, other legend items to about 0.45. Hovering `+N` lights every
segment whose legend item is currently hidden. Leaving the lane clears the
highlight. Delegated `pointerover`/`pointerleave` on the lane with a 120 ms
opacity transition; nothing repaints and nothing is fetched.

Total lanes split each segment from its `clock_breakdown`: a solid worked span plus a dashed off-clock tail (`bob-stats-lane-off-clock-tail` on the bar and matching legend tails). Off-clock lanes render dashed segments in the item's hue. The morph key carries the clock (`windowKey` = `range.start..range.end::<clock>`), so a clock switch re-morphs even on the same range.

On a range change (`windowKey` = `range.start..range.end::<clock>`), when the
document is laid out and `(prefers-reduced-motion: reduce)` does not match,
each segment's `flexGrow` starts at its old value (or 0 for new keys),
`.bob-stats-lanes-morph` carries `flex-grow 280ms cubic-bezier(.2,.8,.2,1)`,
and the next animation frame sets the final values. Keys that left the
window are simply not rendered. Without layout or `requestAnimationFrame`,
final values are set at once. First paint, same-window revalidation,
`statsRenderLocally` re-renders, and the skeleton never morph.

No `worked` metric, or not minutes, or `summary.total` is null: render no
lanes and no element. Total 0: show the roots lane as an empty track
(`--background-modifier-border`) with `no Pomodoros`, omit the types lane,
and read `0m worked`. No positive root or area parts: omit the roots lane.
No positive type parts: omit the types lane. Neither: render no lanes.
Skeleton (first paint only): two invisible legend lines plus two empty 6 px
tracks, so the tiles do not jump when the report lands. An error card means
no lanes.

The group has `role="group"` and
`aria-label="Where the time went, <range.label>"`. Each legend
`aria-label` reads
`Time by root parent, <range.label>: bob 28h 36m (23%), … Show details below.`
It lists every segment; the types lane says `<ClockName> by type` and the area
fallback says `<ClockName> by area` (for example `Total by type`). The group sentence is `Where the time went · <metricLabel>[, <range.label>]` and each lane reads `<sentence>, <span>: … Show details below.`. `:focus-visible` gets a 2 px
`--interactive-accent` outline. Under `forced-colors`, segments are
`CanvasText`, gray and hatch are `GrayText`, gaps stay page background, and off-clock tails and dashed Off-clock segments stay dashed `CanvasText` on `Canvas`. The Day strip lanes are unchanged.

### Day strip

The Day strip is the daily member of Bob's stats-strip family. Period notes
use the same six facts, typical line, home/type lanes, and parts columns;
`bob periods show <PERIOD> -f json` supplies their render-ready data. See
[Period reports](periods.md#period-reports) for its JSON contract and the
week, quarter, year, and all-time members.

In desktop Obsidian, a Day strip renders as the first child of the
rendered `bob-plan` block in canonical daily notes (`YYYY/YYYYMMDD.md`),
with the `.bob-plan` badges directly after it, in Live Preview and
Reading view. It summarizes that note's date, called D below. Daily
notes without a `bob-plan` block show no automatic strip. The last painted
bar is the strip's last line, so it reads as
the separator above the badges. A read-only Bank Badge follows the strip
for the same day when it has counted money or waiting rows. `## Pomodoros` carries no total; the
strip repeats it, so the heading stays bare.

Line 1 holds six facts (`worked`, `reviewed`, `done`, `created`,
`review_closed`, `gaps`, in that order). Each fact stacks three tiers: the
report's metric label (small, uppercased, muted), the D point value
(large, tabular), and a quiet sentence-case typical-day line that keeps
its space on every fact, boolean and skeleton included. Facts share the
line's width in columns split by hairlines and fold into three columns
below about 34em. In numeric displays, the unit letters are set smaller.
Numeric and word values show bob's `display` exactly. WORKED and GAPS
figures take identity inks — green and red — only when bob reports a
positive, finite minute value. Zero, missing (`–`), not-tracked, and
skeleton figures stay uncoloured. Today's provisional figures are inked
because they are bob's counted values. The off-clock hint wears the
soft green and today's open-gap hint wears the soft red, only for bob's
positive minute values; a stale frame mutes both. The uppercase head,
the typical line, noted-gap caption, coverage text, and gap thread stay
neutral. Colour is never the only carrier: the WORKED and GAPS
labels, aria-labels, and tooltips stay unchanged. Week, quarter, year, and
all-time Stats Strips share these inks. The typical line
paints bob's `typical` object and calculates nothing: an SVG ▲, ▼, or
`=` mark (when `relation` is `above`, `below`, or `equal` and D is not
provisional), the fixed word `typical`, and bob's typical `display`.
Today has no mark, so the text starts flush with the value. Short
history paints `typical –`. Missing, not-tracked, boolean, skeleton, and
older-bob facts keep a blank reserved line. The line is `aria-hidden`;
bob's `words` go on the fact's `aria-label` (`<label> <display>[ so
far], <words>` for ready and short facts) and `detail` is inserted into
the tooltip right after the date line. Boolean facts paint a status mark
chosen from the point: a green check for met, a red ✕ for missed, and
the yellow In Progress half-ring while today's review is still open.
Bob's `display` stays the accessible text and tooltip when there is no
typical sentence. When today's review flips from not yet to met on a
live, non-stale repaint of the same day, the check draws itself once.

| Situation | Reference line | Fact aria-label |
| --- | --- | --- |
| Finished day, above | `▲ typical 4h 20m` | `Worked 5h 00m, 40m above the typical day of 4h 20m` |
| Finished day, below | `▼ typical 4h 10m` | `Worked 3h 25m, 45m below the typical day of 4h 10m` |
| Finished day, equal | `= typical 25` | `Done 25, the same as the typical day of 25` |
| Today (provisional) | `typical 4h 10m` | `Worked 2h 10m so far, typical full day 4h 10m` |
| Fewer than 4 usable days | `typical –` | `Reviewed 60, no typical day yet` |
| D has no value | blank | unchanged (`Reviewed –`) |
| Review closed (bool) | blank | unchanged |
| Skeleton | blank | unchanged (`Worked, loading`) |
| Older bob (no `typical`) | blank | unchanged |

The top lane row carries the meta and the switch: one
`span[role=link]` with as many roots as fit the line in bar order — each
a hue dot, the legend label, and the value — then one `+N` counter in
their place, with the timestamp (`so far · HH:MM`, the fetch time of the
shown report, not the wall clock) right-aligned on today's note only.
The roots bar is a 4 px fully rounded `div` (`aria-hidden`) with one
segment per root, `flex-grow` set to minutes and 2 px gaps of note
background between segments, never track colour. Each segment's `title`
reads `<label> <display>`; the track (`--background-modifier-border`)
shows only when the bar is empty or in the skeleton. Below it, the
types legend sits over the types bar. The types legend has no meta, so it gets the full width
when both lanes show; in types-only view the types row takes the top-row
position with the meta and the switch. There are no history marks, and no separate Stats
link: every fact is itself the link to Stats, and each bar is a second
mouse-only target for its legend's action. When the day's valid Worked point carries positive off-clock time,
a quiet `◌ +<Bob's off-clock display> off-clock` hint renders below WORKED beside the typical line (raw `Nm`
when only the numeric share survives; missing, zero, invalid, and older reports show no hint). The hint is its
own keyboard stop and opens Stats with D pinned and the Off-clock lens selected; ordinary WORKED facts and lane
actions explicitly open Worked so a remembered Off-clock choice never changes their meaning. A metric hidden by
`stats.hide` is omitted from the strip, not faked. The sixth fact is GAPS:
settled uncovered minutes inside the day's span of timed Pomodoros, with
bob's typical line unchanged; an older bob without `gaps` omits the fact.
Today only, a quiet `┄ +<open display> open` hint renders below GAPS beside
the typical line. It is its own keyboard stop and opens Stats with D pinned
and `gaps` focused. Worked keeps its existing meaning while Gap Time counts
off-clock sessions as tracked.

Below the facts sits the shared day ribbon, painted from the report's
`day_spans` block for D (supported `version: 1` only; absent blocks, unknown
versions, and no-span days paint no ribbon, and a day covered by the metric
series but omitted from `day_spans` degrades safely instead of borrowing
another date). Its left legend reads `<start> → <end> · span <display>`;
today's right side reads `<coverage> tracked · so far · HH:MM`, past days
read `<coverage> tracked`. Sessions paint as beads in the lane hue (roots in
Both/Roots, types in Types) with off-clock beads in the same identity at a
light tint and dashed outline; gaps are neutral hairlines labelled in the Gaps
red ink only where bob marks them `labelled`; the open gap is a dashed accent
thread to a now tick and the running bead ends at now. A 60-second clock
advances only the live edge from bob's `as_of` while a live current-day
ribbon is visible.
Hovering shows the exact Gap Time tooltip; clicking a gap (today only) copies
its `x=~HHMM` fill verbatim, clicking a session opens its ledger line, and
clicking blank track opens Stats with D pinned and `gaps` focused. The ribbon
is one `role="img"` tab stop labelled with bob's spoken summary; Left/Right
walk segments, Enter acts, and doubtful days show a `◆` warning with an
actionable row that jumps to the ledger line. `Toggle Day ribbon` and
`stats.day_ribbon` (default `true`) hide or restore the ribbon while leaving
GAPS and the other facts available.

A quiet switch at the right of the top lane cycles both bars → root
parents only → types only. It speaks the strip's own marks: a `●` dot for
root parents and a `■` rounded square for types, filled when shown and
hollow when hidden. It never moves between presses, and its tooltip names
the current view and the next one. The view is read from memory, never from
disk, during a paint; every switch repaints from the cache without spawning
`bob`. The switch paints only when both lanes are available; on a
zero-Pomodoro day or a day with no type parts it is absent, and the shown
lane always matches the choice whenever the switch is visible. The skeleton
paints the lanes of the current view plus an invisible inert placeholder;
stale matches ready and the switch works. The group `aria-label` names only
the shown lanes. When the view changes on the same day, the newly shown lane
fades in softly over 160 ms; data repaints, day changes, first paints, and
skeleton → ready never animate.

Segments group D's `worked` minutes by root parent (see
[pomodoro-homes.md](pomodoro-homes.md)), in the same order as
the Stats page's "Where the time went" bar: area hue-slot order, then
label, then muted roots, with buckets last in gray. Every coloured root parent
in the bar gets its own colour: roots claim their reported hue in
case-insensitive label order, then key order, and roots that lose a collision
take the next free palette hue in that same order. Minutes do not affect the
assignment. A root whose
catalog `hue_source` is `muted` (a grey `color:` slot) stays gray: it is never
shaded, never takes or claims a palette hue, and sorts after the coloured
roots and before the buckets. `unlinked` and `unfiled` stay gray. A report without `root_parent` parts, from an older
bob, falls back to `parts.area`, and the copy then honestly says
"Time by area". The legend names as many roots as fit the line. It drops
the lowest-minute roots first, keeps bar order, and puts one `+N` counter
(whose `title` lists the hidden roots as `<label> <display>` in bar order)
in their place. It switches to names-only when that names more roots.
Legend items never shrink, so labels never ellipsize. The legend link's
`aria-label` and `title` read `Time by root parent: <label> <display>, …`,
listing every segment, and the group `aria-label` sentence uses the same
phrase.

Each legend item paints a `legendLabel`: for `root_parent`, the bare catalog
`label`; in other dimensions it uses the row label. When
two or more of the day's segments share a `legendLabel` ignoring case, each
of them paints its full `label` instead. Tooltips and accessible sentences
keep full labels: each legend item's `title` reads `<label> <display>`, and
bar segment titles, the `+N` title, and the legend and group `aria-label`
sentences do too.

The type lane splits the same `worked` minutes by task type. One
segment per positive key in D's `parts.theme`, displayed with
`parts_display.theme[key]`. Labels come from `report.theme_hues[normalize(key)].name`
when present, else the part key; `(unnamed)` and `other` keep their keys.
Coloured types sort by minutes descending then label; gray segments
follow, with `(unnamed)` last. Colour is identity from Bob's type hues
(`theme_hues`, else the plugin's `pomodoroThemeHueFor` fallback): a palette
hue, or gray for exempt, unconfigured, a type named after a grey area,
`(unnamed)`, and `other`. Among coloured
segments that share a hue, shades are assigned in case-insensitive label
order, then key order; segment position stays ordered by minutes. The first
keeps the exact hue, the second is
`color-mix(in srgb, <hue> 65%, var(--background-primary))`, and every
later one is `42%`. Gray is never shaded. `bob types color` pins remove
a recurring collision. Each type legend item is a rounded-square swatch
(the legend-dot footprint), the ALL-CAPS name, and the value. The fitter
is the same as the roots legend, independently. Titles read
`<label> <display>`; the types legend's `aria-label`/`title` start with
`Time by type`. When `report.sessions` lists a session dated D whose
name splits into two or more components, the title appends `Pomodoros
with several types are split evenly between them.` The group
`aria-label` appends ` Time by type: <label> <display>, ….`.

Bob owns every value: labels, values, part displays, definitions, and
the typical-day `display`, `words`, and `detail` all come from the
report. The strip derives its colours from the report's area hues, type
hues, plus status inks for boolean marks. The typical line has no hue.
The strip writes its own fixed copy only (`so far`, `typical`,
`refresh failed`, `no Pomodoros`, `Day stats unavailable — …`, `Retry`)
plus accessibility sentences and date words derived from D.

Display states: today in progress shows provisional values with
`so far · HH:MM`, and an unmet closeout shows the yellow In Progress
half-ring. A past day shows values with no meta; a missed closeout shows
a red ✕ and a met closeout shows a green check. A stale cached frame
mutes the mark ink like the numerals. `not_tracked` shows `–`.
`missing`, or a report warning for D, shows `–` (or the display) plus a
small `⚠` beside the label; the mark still paints when the point has
one. The roots legend and bar are omitted if `worked` is absent, is not
measured in minutes, or has no nonempty `parts.root_parent` (or fallback
`parts.area`) anywhere in its daily series.
Otherwise a zero worked day with `quality: ok` shows an empty roots track and
`no Pomodoros`; the type lane is absent. The type lane is omitted whenever
`worked` is absent, is not in minutes, no daily point has a nonempty
`parts.theme`, or D has no positive type part. With no bar or status text, the
roots row holds the meta alone.
A future daily note shows nothing: no element height, no spawn. The first
load paints a skeleton in the loaded geometry, including both empty bar
tracks and a round placeholder for the boolean fact. A failed refresh keeps the cached values, in muted text, with
`refresh failed` (today: `so far · HH:MM · refresh failed`). A failure with nothing cached shows
one muted line, `Day stats unavailable — <title>.`, plus a `Retry` link;
when bob is not found the line names `stats.bob_path`. Mobile and hosts
without process-launch support render no strip. The strip never shows
another date's result while loading: a report whose
`today` predates the local date is never shown as "so far".

Where it renders: a stable host as the first child of the rendered
`bob-plan` block — on first paint and every 5 s repaint, in both Live
Preview and Reading view, because both run the code-block processor. The
host node is never detached. With no host (strip off, future day,
non-daily note, dashboard), `.bob-plan` stays the first child as before.
Nowhere else automatically: not under the
dashboard's `bob-plan` block or any non-daily note, not in hover
popovers, embeds, or canvas nodes, not in source mode, and not on mobile.
A `bob-day-stats` code fence embeds a strip in another note, such as a
weekly note, with `day: YYYY-MM-DD` in its body. The date can be omitted
only in a canonical daily note, whose path supplies D. Otherwise the fence
asks for a daily note or an explicit date. An explicit fence and the
automatic strip can both appear in the same daily note.

Interaction: clicking a fact opens Stats with D pinned and that metric
focused; clicking the roots legend or the roots bar opens Stats with
`worked` focused, D pinned, and "Where the time went" on the Root
parents view revealed; clicking the types legend or the types bar
opens the same pin on the types view (`openStatsForDay({ panel:
"themes" })`). The switch is a `span[role=button]` and never opens Stats;
click, Enter, and Space advance the cycle once, and focus survives the
repaint. A plain click reuses an open Stats tab; Ctrl/Cmd-click and
middle-click always open a new tab. Enter and Space
activate facts, the legends, and the switch. `mousedown` never steals focus (each bar
and the switch call `preventDefault`), so vim keeps working.
Facts, the legends, and the switch are keyboard stops
(`tabindex="0"`); the bars have no tabindex: the strip contains no
`<button>` elements.

Layout: `.bob-day-strip` keeps `margin: .5rem 0 0` and
`container-type: inline-size`. `.bob-plan-has-day-strip > .bob-plan`
takes `margin-top: ~.7rem` and keeps `margin-bottom: 1rem`. The top lane
row sits `~.35em` below the facts, its bar `~.45em` below that row, and a
following lane row `~.6em` below the bar, with no card, border, background, shadow, or button.
The `.6em` gap follows a bar. Height budget at a 16 px base: at most 132 px when the facts fit on one
line (540 and 700 px), at most 198 px when they wrap once (410 px); single-lane
views hold at most 100 px one-line and 166 px wrapped. A painted hint adds at
most 10 px and the painted ribbon adds an explicit at most 46 px (24.5 px
measured, 44.8 px with the doubtful-day warning row); ribbon-off, hint-less
strips keep the lane budgets. Six facts share one line at 540 px: below a
38 em container the facts tighten their side padding (0.5 em to 0.35 em) and
the reference line its gaps so the sixth fact's reference fits without
clipping; wider strips keep the roomier spacing.

Data: the strip reuses the cached default Stats report when that report
is day-grouped, its daily series covers every date D−7…D, and D is
before `report.today`, or D and `report.today` both equal today's date
on the device. Week- and month-grouped default reports (when
`stats.range` is 92 days or longer) never cover D, because their
`daily_points` do not carry `typical`; a cold-cache today fetch that
settles with such a report re-selects at once and fetches the explicit
`-g day` range.
With no cached report, today's strip requests the default report; past
days request `bob stats show -a -f json -g day -r <D-7>..<D>`.
That explicit range is also used when the cached default lacks coverage.
A report from before local midnight is not reused for its formerly
provisional day or a later date.

Refresh: cached values paint without running `bob`. Automatic strips wait
for a visibility notification before fetching; without an observer, they
check whether the block is connected and shown. Backgrounded or hidden
strips make no requests. A visible strip fetches missing data; cached
data refreshes after a vault change or ten minutes of age, with a minimum
age of 30 seconds for today and ten minutes for past days. Strips and the
Stats page sharing a cache key share one running request.

Controls: `stats.day_strip` in `~/.config/bob/config.yml` (`true` by
default) is the durable on/off for the automatic host — explicit fences
still render when it is `false`. The `Toggle Day stats` command toggles
automatic strips for the current plugin session. The switch and the `Cycle
Day stats bars` command set one view for every Day strip on the device; the
view is remembered on this device. Period strips keep their own chart view
and the `Cycle period stats charts` command, independent of the Day preference.
`stats.day_strip` and `Toggle Day stats` still govern the automatic Day strip.
`stats.day_ribbon` in `~/.config/bob/config.yml` (default `true`) gates the
shared day ribbon; hiding it leaves GAPS and the other facts available, and a
config or session change repaints from cache without writing settings or note
content. The `Toggle Day ribbon` command toggles the ribbon for the current
plugin session.
`stats.bank_badge` (default `true`, with `stats.bank_chip` as an alias)
controls the Bank Badge after every Day and period strip, including fences.
`stats.bank_period` (default `true`) independently gates the Bank Period Charts
panel that follows the badge on period strips; see
[Bank period charts](bank.md#bank-period-charts).
Opening or refreshing a strip never changes note bytes and never appends
journal events.

Period strip geometry: each chart plot is 44 px tall in Both and 62 px in a
single view; bars are `min(24px, slot − 2px)`, centered. Roots chart bob's
configured top-N root parents and Types chart the configured task types;
folded remainder and unattributed time use neutral fills (light rest, hatched
unlinked/untyped). An untracked child period shows only a short dotted ghost
(about 35% of plot height) and a future period shows only the 2 px baseline
stub. Legends name every series and compact full values to `display_short`
before wrapping to at most two lines; a newly shown chart fades in over
160 ms while data repaints never animate (reduced motion disables the fade).
Year weeks group by quarter with `Q3 · short` captions and no per-column
values; below about 400 px the year falls back to four quarter columns with
`Q1` captions and short values. All-time quarters group by year with short
values; leading untracked years collapse into one quiet ghost. Alt+Enter
opens Stats for the whole child period, pinning the day for day columns.
Older bob versions keep the Roots chart with an update note. Height budgets
at 700–1000 px run about 260–282 px for Both and 215–238 px for a single
view; at 320–410 px legends and facts wrap (Both about 350–370 px).

### Browser preview and fixtures

The fixture-driven real-browser preview exercises the production `bob-stats` block
renderer, SVG chart helpers, context panels, stylesheet, and event handlers. From the
bob-plugins checkout, run:

```sh
npm run build
node scripts/preview-stats-block.cjs --out /tmp/bob-stats-preview
```

The script discovers an installed headless Chromium, creates a standalone
`index.html`, captures the light/dark and narrow/wide matrix under the output directory,
and writes `matrix-report.md` with the browser and renderer versions plus interaction
checks. The HTML embeds the built renderer, stylesheet, and fixtures; it opens directly
from disk without a server. These preview outputs are not part of `npm test` or
`npm run validate`.

`scripts/fixtures/stats/README.md` records how to regenerate `canonical.json` from the
bob-cli golden vault with a pinned `BOB_NOW`. The `synthetic-*.json` files are clearly
labeled presentation-only cases for grouped buckets, signed values, medians, long labels,
and empty or all-null states. They do not describe vault data or validate metric
semantics.
