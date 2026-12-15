---
title: Task birth and close minutes
description: Storage, validity, placement, and witness contract for the created_at and closed_at minute companions on task lines.
---

# Task birth and close minutes

This page is the storage, validity, and witness contract for the two minute
companions on `#task` lines: `created_at` (when the task was born) and
`closed_at` (when it was done or cancelled). bob-cli owns the resolver and
placement helper (`src/native/task_instants.rs`) and the authoritative
[vectors](#vectors). The JavaScript twin in bob-plugins copies those vectors
byte for byte. If an implementation disagrees with a vector, fix this page
first in the same change.

Related contracts:

- [Task date marks](date-marks.md#minutes) owns how a valid companion is
  shown.
- [Task freshness §3](freshness.md#3-placement-rule) owns the trailing run
  and the freshness group's order.
- [Task anatomy](task-anatomy.md#roles) owns which list lines are tasks,
  requirements, drawers, link rows, logs, and notes.

## Storage

```text
- [ ] #task Call the dentist [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^dentist
- [x] #task Call the dentist [closed_at:: 2026-12-14T19:42] [created_at:: 2026-12-14T19:15] [created::2026-12-14] [completion:: 2026-12-14] ^dentist
```

- **Keys.** `created_at` pairs with `created`. `closed_at` pairs with
  `completion` on a done line (`[x]` or `[X]`) and with `cancelled` on a
  cancelled line (`[-]`). One close key serves both close states.
- **Tasks fields stay dates.** `created`, `completion`, and `cancelled` stay
  `YYYY-MM-DD` forever, so Obsidian Tasks, Dataview, and the Rust parsers
  read them unchanged.
- **Optional and Bob-owned.** A companion is optional. Only Bob writes one,
  and every writer emits the bracket form `[key:: value]`.
- **Value.** Strictly `YYYY-MM-DDTHH:MM`: 16 bytes, zero-padded, a capital
  `T`, hour `00`–`23`, minute `00`–`59`, a valid calendar date, no seconds,
  and no offset. It is the local wall-clock minute in Bob's day zone (the
  configured `timezone`; `BOB_NOW` and `DATE` override the clock).
- **Midnight is real.** `…T00:00` means the task was born or closed at
  midnight. A companion has no sentinel: an unknown minute is an absent
  companion. This differs on purpose from [note stamps](date-marks.md#stamps),
  where `00:00` means "no time given". Never harmonize the two rules.
- **No backfill.** A date without a companion is valid day-precision
  history. Nothing ever invents a minute for an existing line.

## Field grammar

Readers judge each line on its own.

1. **Masking.** Inline code spans are masked first. A run of N backticks
   opens a span that the next run of exactly N backticks closes. An
   unmatched run is literal text. Masked bytes are never fields.
2. **Occurrence gate.** For a key K, count `(^|[^A-Za-z0-9_-])K\s*::`,
   case-insensitive, on the masked line. This is the
   [date-mark gate](date-marks.md#eligibility-and-folding), so
   `created\s*::` never matches `created_at::`.
3. **Canonical field.** `[K:: V]` or `(K:: V)` with:
   - a matching bracket pair;
   - ASCII-space padding only, zero or more spaces, after the opening
     bracket, after `::`, and before the closing bracket;
   - a lowercase key that touches `::`.

   Companions take the strict minute value. Partners (`created`,
   `completion`, `cancelled`) take a strict `YYYY-MM-DD` date. A partner is
   **valid** iff its key occurs exactly once and that occurrence is
   canonical. This is the date-mark eligibility rule, so a companion can
   only be valid when its partner's date mark renders.
4. **Task line.** A `#task` line is a list item with a one-character
   checkbox. Leading `>` quote markers are stripped first (the
   [freshness §3](freshness.md#3-placement-rule) rule), and indentation is
   allowed. Some whitespace-delimited token of the line must equal `#task`.
   Status `x` or `X` is done, `-` is cancelled, and anything else is open.

## Placement

Scan the trailing run the way [freshness §3](freshness.md#3-placement-rule)
does, with `closed_at` and `created_at` added to the run-extending
non-Tasks keys beside `fresh`, `refresh`, `keeps`, and `unblocked`.
Companions are never part of the Tasks suffix. Let S be the start of the
Tasks suffix (its leftmost Tasks element) and R the start of the run.

A companion is **placed** iff all three hold:

- the line is a `#task` line;
- the line has a Tasks suffix;
- R ≤ companion start < S.

Readers therefore accept any order inside the run, including the stale-host
order `[created_at::] [fresh::] [created::]` that an older freshness stamper
writes. A companion is **misplaced** anywhere else:

- inside or right of the Tasks suffix;
- detached in the description;
- on a line with no suffix, for example a companion after a trailing `^id`;
- on a non-`#task` line.

Writers emit the canonical order, then the Tasks suffix:

```text
[fresh::] [refresh::] [keeps::] [unblocked::] [closed_at::] [created_at::]
```

`closed_at` sits left of `created_at` so `created_at` stays adjacent to
`[created::]` whenever `created` leads the suffix. A freshness stamp lands
left of both companions, so a `%f` birth reads
`[fresh::] [created_at::] [created::]`.

## Validity

The first failing rule wins, and each companion key gets at most one issue:

| Order | Code | Applies to | Fails when |
| --- | --- | --- | --- |
| 1 | `task_time_duplicate` | both | more than one gated occurrence of the key |
| 2 | `task_time_malformed` | both | the single occurrence is not canonical, or its value is not a strict minute |
| 3 | `task_time_misplaced` | both | not [placed](#placement) |
| 4 | `task_time_on_recurring` | `created_at` | the line has any gated `repeat` occurrence |
| 5 | `closed_at_on_open_task` | `closed_at` | the status is open |
| 6 | `task_time_mismatch` | both | the partner is not valid, or its date differs from the companion's date part |

`closed_at` stays valid on a closed recurring occurrence. Only a valid
companion yields a minute. Every reader treats anything else as absent: the
date mark falls back to its plain day, the companion shows as a
[repair pill](date-marks.md#repair-flag), and lints report its code once they
ship (see [Rollout](#rollout)).

## Resolver

`task_instants(line)` returns one value per line:

| Field | Shape | Present when |
| --- | --- | --- |
| `created` | `{date, minute}` | the line is a `#task` line with a valid `created` partner; `minute` is set iff `created_at` is valid |
| `closed` | `{status, date, minute}`, `status` is `done` or `cancelled` | the line is a closed `#task` line and the matching partner is valid; `minute` is set iff `closed_at` is valid |
| `issues` | list of `{key, code}` | always; `created_at` first, then `closed_at` |

The resolver reads only the line. It never reads frontmatter, file times,
git, or inherited page fields: Dataview task rows inherit a page `created`,
and that is not task birth.

## Placement helper

`place_instant(line, key, minute)` returns `{line, changed, refused}`:

1. Remove every exact-key occurrence of `key`, collapsing the whitespace
   each removal leaves, as the freshness helpers do.
2. Recompute S and R.
3. Peel the whole run [R, S) off the head. Re-emit its freshness-group
   fields with their bytes and relative order kept, then both companions in
   canonical key order (the new `[key:: minute]`, and the other companion
   with its bytes kept), then a single space and the suffix bytes unchanged.
   Stale orders come out canonical.
4. Run the resolver on the result. If `key` is not valid there, return the
   **input** unchanged with `refused` set to the resolver's code for `key`.
   The helper can therefore never write an invalid companion: the
   recurrence, open-line, partner, and placement checks all fall out of the
   resolver.
5. `changed` is false when the output equals the input byte for byte.

`remove_instant(line, key)` removes every exact-key occurrence with the
same whitespace collapse. It is a no-op when there are none.

## Witness rule

> Bob writes a minute only when the write is the moment, or an authoritative
> source reports the moment. Otherwise it writes the date alone.

- One clock sample per gesture (a capture draft, a cascade, a sync run) is
  shared by the date fields, the companions, and the logs
  ([Task log entries are stamped at write](develop/decisions.md#task-log-entries-are-stamped-at-write)).
- A companion is written only when its date equals both the partner date
  the same gesture writes and the gesture's wall-clock date. A backdated or
  other-day-attributed write gets the date alone.
- Never on `[repeat::]` lines, except `closed_at` on the closed occurrence
  after the next occurrence spawns.
- Reopen strips `closed_at` together with `completion` or `cancelled`.
- Ambiguous writers default to date-only: never invent precision.
- Day buckets (`scheduled`, `fresh`, `unblocked`) never get times.
- `bob task tidy` repairs open lines only and never rewrites closed lines.

| Writer | `created_at` | `closed_at` |
| --- | --- | --- |
| Gesture-born creation: capture (CLI, Mac Capture, agents), project-note capture, `O` open-line task, `#task` snippet, Task Split, promote, project seed (both directions), `bob ref create` reading tasks, book births, successor/Close Card creations | yes — the gesture's clock | — |
| Google Keep import | yes — Keep's own creation instant projected to Bob's zone | — |
| Bob closes: `=x`, Ctrl+Enter, Close Card, complete label, successor-offer close, decay Drop, project-cancel cascade (one shared minute), mail close, `bob task complete` / cancel, `bob ref` checkbox flips | — | yes, iff the close date equals the wall-clock date |
| `[repeat::]` lines | **never** | on the closed occurrence only, added after Tasks (or Bob's settle) spawns the next occurrence |
| Reconstructions: gmail/gcal sync, born-done and past-day event closes, Highlights annotation and PDF checkbox sync, ref-library migration, template copies | no | no |
| Reopens: every path that strips `completion`/`cancelled` (task-move restore `--reopen`, gmail reopen, project-cancel restore, project reopen, JS cycler un-toggle) | — | stripped by the same pair helper |
| Raw Tasks checkbox click or Tasks edit modal (no Bob code) | no | no; the mark shows the plain day (`✓ today`) |

## Never on

Companions belong to `#task` lines only. They never go on requirements,
drawers, managed link rows, log rows, or note bullets (see the
[task anatomy roles](task-anatomy.md#roles)). A requirement is met with its
task, so it has no close minute of its own. A note's own minute is its
[stamp](date-marks.md#stamps) lead, never a companion.

## History

Every line written before companions existed, and every line a date-only
writer produces, is valid day-precision history. No migration, tidy pass,
or reader infers a minute from frontmatter, file times, git, or task logs.
A Tasks checkbox click writes `completion` without `closed_at`, and the
mark shows the plain day. Closed lines are never rewritten to add, move, or
repair a companion.

## Rollout

Writers that emit companions: none yet.

Readers in place:

- Rust: the resolver and placement helper, and freshness placement
  (freshness vectors P21–P26 and UB20).
- bob-plugins: the bob-ledger-tools `taskInstants` twin, published as the
  `api.taskInstants` namespace (v1, `resolve` / `parseMinute` / `place` /
  `remove`), which runs every vector here; and freshness placement
  (`stampLine`, `keepLine`, `setRefreshLine`, `markUnblockedLine`), which
  runs P21–P26 and UB20. Chip, tooltip, owner-name, and snippet title
  cleaners drop both companions, and Navigation Hotkeys' end-append
  property writers refuse them.

A host that has not run `bob plugins sync` since then still runs the old
JavaScript stamper, which writes the stale-host order (P22) that every
reader accepts. Later changes append their writers, lints, tidy repair,
and JSON here.

## Vectors

`tests/fixtures/task_instants/vectors.json` is the single source of truth
for this contract. bob-cli owns the file; bob-plugins copies it byte for
byte, and a behavior change edits bob-cli first. A Rust test runs every
case. Each case has an `id` and an `op`:

| Op | Ids | Checks |
| --- | --- | --- |
| `resolve` | `TI*` | `task_instants` output: `created`, `closed`, and `issues` |
| `minute` | `TM*` | the strict minute grammar: the canonical string or `null` |
| `place` | `TP*` | `place_instant`: the output line and the `refused` code |
| `remove` | `TR*` | `remove_instant`: the output line |

`tests/fixtures/task_instants/README.md` documents the shape and the
coverage list. Display vectors live in
[Task date marks](date-marks.md#conformance-vectors) (DT1–DT7, DN10–DN15,
RO3, T10–T12, RA2); freshness placement vectors with companions live in
[Task freshness](freshness.md#9-placement-conformance-examples) (P21–P26)
and [§10b](freshness.md#10b-ub-unblocked-vectors) (UB20).
