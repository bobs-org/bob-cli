---
title: Task birth and close minutes
description: Storage, validity, placement, and witness contract for the created_at and closed_at minute companions on task lines, and for a requirement's created_at birth minute.
---

# Task birth and close minutes

This page is the storage, validity, and witness contract for the two minute
companions on `#task` lines: `created_at` (when the task was born) and
`closed_at` (when it was done or cancelled). It also owns the one narrower
mode of `created_at`: a [requirement's birth minute](#requirements), when it
was added after its task's creation session. bob-cli owns the resolvers and
placement helpers (`src/native/task_instants.rs` and
`src/native/req_instants.rs`) and the authoritative [vectors](#vectors). The
JavaScript twins in bob-plugins copy those vectors byte for byte. If an
implementation disagrees with a vector, fix this page first in the same
change.

Related contracts:

- [Task date marks](date-marks.md#minutes) owns how a valid companion is
  shown.
- [Task freshness §3](freshness.md#3-placement-rule) owns the trailing run
  and the freshness group's order.
- [Task anatomy](task-anatomy.md#roles) owns which list lines are tasks,
  requirements, drawers, link rows, logs, and notes.
- [Task requirements](task-requirements.md#1-what-a-requirement-is) owns
  what a requirement is; [Requirements](#requirements) below owns its birth
  minute.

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
[repair pill](date-marks.md#repair-flag), and a [lint](#lints) reports its
code.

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

`stamp_birth(line, birth)` is the one entry point for birth writers. It
takes the gesture's clock as `Some(minute)`, or `None` for a reconstruction
or an ambiguous writer, and places `created_at` through `place_instant`.
`None`, every refusal (recurring, `created` missing or on another day, no
Tasks suffix, not a `#task` line), and a line that already carries a
`created_at` occurrence return the line unchanged. One trailing `\n` or
`\r\n` survives. Writers never string-append the companion.

The close pair (`set_close`, `insert_close_at`, and `stamp_close_if_missing`
when it inserts) is the one entry point for Rust close writers. Each takes
the gesture's clock as `Some(minute)`, or `None` for a reconstruction, and
first strips every `closed_at` on the line, so a re-close keeps its date
field's spacing and never a stale minute. It then writes the
`[completion::]` or `[cancelled::]` date with its writer family's bytes,
stripping the opposite close date so a line never carries both, and
places `closed_at` through `place_instant` only when the minute falls on
that close date and the line is not recurring. An unclosed `[key::` is
authored text: the scanner never reads into the next `[` or off the line.
`None`, another day, a recurring line, and every refusal (an open checkbox,
not a `#task` line, no Tasks suffix) leave the line date-only. Every clear (`clear_close`,
`clear_close_status`, `clear_close_fields`, and `clear_close_if_dated` when
it removes its date) strips every `closed_at` with the date. Engines never
append, place, or strip the companion themselves.

## Lints

`bob freshness list` and `bob freshness seed` report one warning per issue
the resolver finds, on every task line of any status, beside the other
[freshness lints](freshness.md#4-evaluation). The warning's `code` is the
[validity](#validity) code, `line` is the task's 1-based line, and the
message names the key:

| Code | Message |
| --- | --- |
| `task_time_duplicate` | `more than one <key> field; every one is ignored` |
| `task_time_malformed` | `<key> is not a [<key>:: YYYY-MM-DDTHH:MM] field; ignored` |
| `task_time_misplaced` | `<key> is not in the fields just left of the Tasks suffix; ignored` |
| `task_time_on_recurring` | `created_at on a recurring task; ignored, since Tasks would copy it into the next occurrence` |
| `closed_at_on_open_task` | `closed_at on an open task; ignored` |
| `task_time_mismatch` | `<key> does not match the line's one valid <partner> date; ignored`, where `<partner>` is `created`, or `completion or cancelled` |

A line with two invalid companions reports both, `created_at` first.

## Tidy repair

`bob task tidy` ([§3.4](task-requirements.md#34-tidying-task-blocks)) repairs
the companions on **open** `#task` lines only. Closed lines are history: an
invalid companion there stays as written, is ignored by readers, and keeps
its lint. On an open line, each key is repaired in canonical order
(`closed_at`, then `created_at`):

1. A valid companion that sits left of a freshness-group field, or a
   `created_at` left of a `closed_at`, is placed again with the
   [placement helper](#placement-helper). This fixes the stale-host order.
2. A `task_time_misplaced` companion, or `task_time_duplicate` copies that
   all carry the same strict minute, is placed again when the resolver
   accepts the result. A companion after a trailing `^id`, or detached in
   the description, moves to its slot and keeps its minute.
3. Any other invalid companion is dropped: `closed_at` on an open line (for
   example after a raw Tasks reopen), a mismatched date, `created_at` on a
   recurring line, a malformed value, and duplicates with different
   minutes.

Tidy never writes a field it cannot remove exactly. A companion spelled
with another key case, a field that straddles inline code, or a value that
holds a bracket (which could swallow the next field) stays as written and
keeps its lint. The repaired line may differ from the original only in its
companions, leaked recurring per-occurrence fields (`fresh`, `keeps`,
`unblocked`, `created_at` on an open `[repeat::]` line), and the spacing
around them, so a repair never moves, adds, or removes any other byte of
the line. Tidy's JSON lists each change per task
as `minutes: [{key, code, action}]`, where `action` is `placed` or `dropped`
and `code` is `null` for a valid companion that only moved; `counts` adds
`minutes_repaired`. An open owner's reqs get their own
[requirement repair](#requirement-repair) in the same pass.

## JSON

Rows that already report a task's created or close date add the minute as
an optional sibling. The key is omitted when the line has no valid
companion, so rows without one keep their bytes, and a client decodes it
only if present (`decisions:mac-capture-is-a-thin-client`). A minute is
reported only when its date equals the date beside it.

| Surface | Date | Minute |
| --- | --- | --- |
| `bob capture-complete` `wikilink_task` rows with `-C` / `--closed-tasks` | `closed` | `closed_at` |
| `bob capture-complete` `relation_to` / `relation_from` rows with `-C` / `--closed-tasks` | `closed` | `closed_at` |
| `bob capture-complete` `task_goto` closed rows | `closed` | `closed_at` |
| `bob capture-parse` Go To landing (`@route^block-id`) | `closed` | `closed_at` |
| `bob capture-related` match rows (drafts and `--query`) | `closed.date` | `closed_at` |
| `bob freshness list` queue rows | `created` | `created_at` |
| `bob projects list` projects | `closed_on` | `closed_at` |

The closed-only pickers (`-C` / `--closed-tasks` for Go To Tasks, `((`, `~`, and
`~~`) still order newest close date first; same-day closes then order by
`closed_at`, newest minute first, with rows that carry no minute after the
timed ones. `~~` Closed omits `done/` and daily-note sources.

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
| Gesture-born creation: capture (CLI, Mac Capture, agents), project-note capture, `O` open-line task, `#task` snippet, Task Split, promote, project seed (child bullets and req seeds), `bob ref create` reading tasks, book births, successor/Close Card creations | yes — the gesture's clock | — |
| Google Keep import | yes — Keep's own creation instant projected to Bob's zone | — |
| Requirement heads added after the owner's creation session: Obsidian `o` / `O` req scaffolds and the `- [` assist | yes — the scaffold flush's clock, through the [req write gate](#write-gate) | — |
| Requirement roots added to an existing task: capture's `@route+id` requirement groups, the same-line `@route+id [ ] text` form, and existing-task link bullets; a task merge's new requirement head (`bob task merge`, `>`, merge labels) | yes, the [req mode](#requirements) — the gesture's clock, through the [write gate](#write-gate), on the root only | — |
| Ctrl+] note → req (`toggle_note_req` and its Obsidian twin) | only by [translating](#translation-carry-and-promotion) a plain, unsigned, timed note lead through the req write gate; never a fresh clock | — |
| Bob closes: `=x`, Ctrl+Enter, capture `!`, Close Card, complete and cancel labels, successor-offer close, a live Pomodoro close's completed tasks, decay Drop, project-cancel cascade (one shared minute), task merge retirement, mail close | — | yes, iff the close date equals the wall-clock date |
| `[repeat::]` lines | **never** | on the closed occurrence only: the [recurrence planner](recurring-tasks.md) (capture `!`, Pomodoro, complete labels, and the plugins' `api.taskRecur.commitClose`) writes it in the same edit that spawns the next occurrence, which is born date-only |
| Reconstructions: gmail/gcal sync, born-done and past-day event closes, the tasks a past Pomodoro recording completes (it closes an earlier session), reconcile's settle of ended off-clock Event Tasks, Highlights annotation and PDF checkbox sync, the `bob ref scan` / `sync` reading-task checkbox sync (it mirrors a status set earlier), ref-library migration, template copies, project→task reversal (it copies `created` from the project note's frontmatter, so Bob never witnessed that birth) | no | no |
| Reopens: every path that strips `completion`/`cancelled` (task-move restore `--reopen`, gmail reopen, project-cancel restore, project reopen, a gcal sync reopening a moved meeting, JS cycler un-toggle) | — | stripped by the same pair helper |
| Raw Tasks checkbox click or Tasks edit modal (no Bob code) | no | no; the mark shows the plain day (`✓ today`) |

## Requirements

A requirement (["req"](task-requirements.md#1-what-a-requirement-is)) added
to its task after the task's creation session may carry one birth minute:
the same `created_at` key and strict minute grammar as the task companion,
in a narrower mode. Requirements born with their task stay plain.

```markdown
- [ ] #task Owner task [created_at:: 2026-12-15T12:12] [created::2026-12-15] ^owner
  - [ ] Born with the task
  - [ ] Added later [created_at:: 2026-12-15T12:24]
  - [ ] Added later, anchored [created_at:: 2026-12-15T12:24] ^anchored
    - [ ] Written with its parent: no field
```

**Meaning.** The field records the minute Bob witnessed this line become a
requirement of this task. Moves, re-indents, owner edits, closes, reopens,
and syncs never touch it. A missing field claims nothing: the req was born
with its structural parent, or before birth minutes existed. A req never
gets a `created` partner, a `closed_at`, or any other task field (see
[Task requirements §1](task-requirements.md#1-what-a-requirement-is)).

### Requirement validity

A req's `created_at` is **valid** iff all of these hold:

1. The line is a req by the
   [recognizer](task-requirements.md#1-what-a-requirement-is): a checkbox
   list item without `#task` whose structural parent is a task or a req,
   outside frontmatter, fences, and quotes.
2. After [masking](#field-grammar) inline code, the key's occurrence gate
   matches exactly once.
3. The field is canonical in the bracket form only: `[created_at:: V]` with
   a lowercase key touching `::`, ASCII-space padding only, and a strict
   `YYYY-MM-DDTHH:MM` value (`T00:00` is real midnight). The paren form
   `(created_at:: V)` is not canonical here.
4. It sits in the **trailing slot**: only whitespace and at most one
   trailing `^anchor` follow it, and it does not follow a `^anchor` token
   (there it would break the anchor).
5. The line has no gated `created` occurrence.
6. The line has no gated `closed_at` occurrence.

The resolver (`req_birth`) reads one line. It checks rule 1's line shape (a
checkbox list item without the whole `#task` token, not a quote line); the
req forest adds the position rules, and its nodes carry the valid minute
(`ReqNode.created_at`). Each invalid field gets one issue, and the first
failing row wins:

| Order | Code | Fails when |
| --- | --- | --- |
| 1 | `req_time_duplicate` | more than one gated occurrence of `created_at` |
| 2 | `req_time_malformed` | the single occurrence is not canonical (rule 3), or its value is not a strict minute |
| 3 | `req_time_misplaced` | the line is not a req, or the field is not in the trailing slot |
| 4 | `req_time_with_created` | the line also has a `created` field |
| 5 | `req_time_with_closed_at` | the line also has a `closed_at` field |

Anything invalid is absent to every reader: it renders raw with the
[repair flag](date-marks.md#repair-flag), and nothing silently repairs or
doubles it. The owner's recurrence does not change validity: a hand-written
valid field under a `[repeat::]` owner still reads.

### Semantic req text

One function per language gives a req's semantic text: what the req says,
without the bytes Bob writes around it. It peels, in this pinned order, the
trailing `^anchor`, then a valid req `created_at` (with the space run before
it), then a canonical [note-stamp](date-marks.md#stamps) lead. Invalid
fields and date-colon or malformed leads stay: they are what the line says.
Row keys, row matching, labels, receipts, landing comparisons, and every
JSON or human `text` read it, so adding a valid field never re-keys a row
([row identity](task-dependencies.md#1225-requirements-on-the-successor-card)).
In Rust it is `task_reqs::req_key_text`.

### Effective birth minute

A req's **effective birth minute** is its own valid field, else its
structural parent's effective birth minute, ending at the owner task's valid
`created_at` (else unknown). A plain req was born with its parent, so it
inherits the parent's minute. The reference **R** for a new req head is its
structural parent's effective birth minute: the parent req's, or the owner
task's when the head sits directly under the task. Rust resolves both over
the req forest (`req_effective_birth`, `req_reference_minute`).

### Write gate

One rule serves every req writer. For each newly created req **head**, with
the gesture's one minute M:

1. A write that cannot witness creation (a paste, a raw edit, a sync, a
   template) adds no field.
2. A head written in its owner's creation session (the same capture draft
   that created the task, or the unbroken Obsidian `O`, `Ctrl+[`, `o` chain)
   adds no field.
3. A head under a `[repeat::]` owner adds no field.
4. A head that already carries any `created_at` occurrence, valid or not,
   keeps its bytes.
5. Otherwise resolve R. If R is known and M equals R exactly (the full
   absolute minute, seconds ignored), add no field; else place
   `[created_at:: M]` once. An unknown R stamps.

Children written in the same gesture inherit the head and stay plain. The
comparison is the note gate's
([A note in its task's birth minute](capture.md#a-note-in-its-tasks-birth-minute)):
the day or the clock time alone never matches, and an unknown minute never
matches. Notes under a stamped req still gate against the owner task's
`created_at`.

### Translation, carry, and promotion

Three gestures move an existing req line rather than create one. None of
them samples a clock.

- **Ctrl+] note → req.** A plain, unsigned `*YYYY-MM-DD HH:MM* — ` note
  lead whose time is not `00:00` already records a minute Bob witnessed:
  the note's arrival. The toggle removes the lead and gates its minute M as
  the new head's M (rules 3–5). M equal to R is redundant and leaves the
  req plain. When the gate places nothing for another reason (a recurring
  owner, a `created_at` already on the line, or a refused placement), the
  lead stays verbatim, so no minute is lost. Signed, `00:00`, and
  date-colon leads never translate. In Rust this is
  `req_instants::req_line_from_note`.
- **Ctrl+] req → note.** A valid field becomes the canonical lead
  `*YYYY-MM-DD HH:MM* — ` (`note_line_from_req`). An invalid field, or a
  body that already opens with a lead, keeps every byte. A translated
  toggle round-trips byte for byte.
- **Carry.** The `[>]` stub that replaces a carried req is still a req row,
  so it keeps the req's valid field (reviewer decision
  `carry_stub_keeps_field = yes`). The new task's title drops every
  bracketed field, and the task gets its own birth minute.
- **Promotion.** The project seed removes a req's `created_at` from a
  promoted row before the new task's own birth minute is placed, with or
  without bob-ledger-tools. Descendant reqs that stay reqs keep theirs.

The [Task requirements](task-requirements.md#33-requirement-line-writers)
contract owns the bytes, and the RW (`RW70`–`RW85`) and split
(`SP75`–`SP77`) vectors pin them.

### Requirement helpers

- `place_req_birth(line, minute)` returns `{line, changed, refused}`. It
  removes every exact-key `created_at` occurrence outside inline code, then
  writes `[created_at:: minute]` directly before a trailing `^anchor`, or at
  the end of the line with trailing whitespace dropped. If the resolver
  would not accept the result with that minute (not a req, a `created` or
  `closed_at` on the line, or a same-key field it cannot remove), the input
  comes back unchanged with `refused` set to the resolver's code. One
  trailing `\n` or `\r\n` survives.
- `remove_req_birth(line)` removes every exact-key `created_at` occurrence
  outside inline code with the same whitespace collapse. It is a no-op when
  there are none.
- `req_birth_stamp(head, M, R, owner_recurring, in_creation_session)` is
  the [write gate](#write-gate) for rules 2–5. `head` is the head line,
  optionally followed by the subtree the same gesture writes; only the head
  line is gated, and every later byte is kept. Writers never string-append
  the field.

The Obsidian `o` / `O` req scaffolds and the `- [` assist were the first
writers, and Rust capture and task merges now emit the field too
([Rollout](#rollout)). The Obsidian date marks shipped first, so no writer
emits a field a client cannot render. Writers append their rows to the
[witness table](#witness-rule) as they ship. The req vectors live in
`tests/fixtures/req_instants/` ([Vectors](#vectors)).

### Requirement readers

Every Rust reader shows the [semantic req text](#semantic-req-text), never
the field's bytes, and reports a valid minute as an optional sibling. The
key is the `YYYY-MM-DDTHH:MM` minute. It is omitted when the req has no
field or an invalid one, so a req without one keeps its bytes, and a
client decodes it only if present
(`decisions:mac-capture-is-a-thin-client`).

| Surface | Text | Minute |
| --- | --- | --- |
| Capture preview block lines (`lines[]`, `section_blocks[].lines[]`, `note_files[].lines[]`) | raw bytes (the diff) | `req.created_at` |
| `bob capture-pomodoros --tasks` agenda `lines[]` | `[c] ` plus the semantic text | `req.created_at` |
| Capture successor card requirement rows (`pull_in.groups[].rows[].req`) | `req.text` | `req.created_at` |
| Capture `req_outcomes[]` and receipts | `text`, `message` | — |
| `bob task split` candidates (`candidates[].req`) | `title` | `req.created_at` |
| `bob agents requests` snapshots (`snapshot.reqs[]`) | `text` | `created_at` |

Capture dry-run diffs keep the raw bytes, because they show the write. An
agenda req row keeps its `[c] ` lead so clients still strip it and draw the
diamond from `req`; the rest of the row is the semantic text, so it loses
the field, the trailing `^anchor`, and a converted note lead.

The human CLI cards (the capture requirement card, `bob task split`
candidates, and `bob agents requests --task`) print a valid minute after
the req's text as a dim `+ {label}`, for example `◇ 2 Handles CRLF + Dec 18`.
The label is the [req mark](date-marks.md#requirement-marks) grammar from
the current Bob day (`BOB_NOW` overrides it): `+ 12:24` on the day the req
was added, then `+ yesterday`, then `+ Dec 18`.

### Requirement repair

`bob task tidy` repairs req birth minutes under **open** owners only, after
the owner's own [tidy repair](#tidy-repair) and before the block's order
repair. Closed owners and `done/` notes are history: their reqs keep every
byte. Each req of an open owner is judged with the resolver, whatever its
own mark, and an invalid field is repaired by its issue code:

1. A `req_time_misplaced` field, or `req_time_duplicate` copies that all
   carry one strict minute, is placed again in the trailing slot with
   `place_req_birth` when the resolver accepts the result. A field after the
   `^anchor` or inside the text moves before the anchor with its minute.
2. Any other invalid field is dropped: `req_time_malformed`, duplicates
   with different minutes, `req_time_with_created`, `req_time_with_closed_at`,
   and a misplaced field the resolver refuses to place.

Only the req's `created_at` fields and the spacing around them change: the
`created` or `closed_at` beside a dropped field stays. A field spelled with
another key case, straddling inline code, or holding a bracket in its value
stays as written. Tidy's JSON lists each change per task as
`req_minutes: [{line, text, key, code, action}]` (`line` is the req's
1-based line before the pass, `text` its semantic text after it, and `key`
is always `created_at`), and `counts.minutes_repaired` counts these with the
task-line companions. The human preview names each as
`req created_at placed (req_time_misplaced)`.

## Never on

Companions belong to `#task` lines, plus the one narrower mode for
[requirements](#requirements): a req's `created_at` birth minute. They never
go on drawers, managed link rows, log rows, or note bullets (see the
[task anatomy roles](task-anatomy.md#roles)). A requirement is met with its
task, so it never has a close minute or a `created` partner. A note's own
minute is its [stamp](date-marks.md#stamps) lead, never a companion.

## History

Every line written before companions existed, and every line a date-only
writer produces, is valid day-precision history. No migration, tidy pass,
or reader infers a minute from frontmatter, file times, git, or task logs.
A Tasks checkbox click writes `completion` without `closed_at`, and the
mark shows the plain day. Closed lines are never rewritten to add, move, or
repair a companion.

## Rollout

Writers that emit companions:

- Capture (CLI, Mac Capture, agents) and project-note capture stamp every
  new `#task` line with the draft's minute: plain tasks, `^id`, `:` and
  `%z` tasks, `%f` / `%f0` births, the tasks `*`, `~~`, and `&` mint IDs
  for, and a queued reference's fallback line. A project-note resident is
  stamped when Bob writes its `created`; the `^prj` line, the placeholder
  row, and a body that brings its own `created` stay date-only. Gmail-filed
  tasks are reconstructions and stay date-only. See
  [Capture](capture.md#bob-capture).
- Task Split, the Close Card's requirement carry, and Google Keep imports
  stamp every task they create. `bob task split` samples one clock per run
  (retries included) for each new task's `created` and `created_at`, and
  the Close Card carry uses the capture draft's clock; a minute on another
  day than that `created` stays date-only (split vectors SP70–SP74). `bob
  gkeep pull` writes Keep's own creation instant in Bob's day zone, seconds
  dropped, never the pull's time; a revision carries the same instant, and
  an instant that does not parse leaves the line date-only. See
  [Split bullets out into tasks](task-split.md#2-what-it-writes) and
  [Google Keep](gkeep.md#rendering-and-escaping).
- bob-plugins birth writers (`created_at`): the `O` open-line task
  (`- [ ] #task  [created_at:: M] [created::D]`, caret after `#task `),
  promote (Ctrl+Shift+] on a bullet, when it adds `created` itself), the
  bob-ledger-tools `#task` snippet, Task Split and the requirement carry,
  and project seed (child bullets and requirements that become tasks).
  Each samples one clock per gesture from the Obsidian host's local clock,
  the same clock as the `created` date it partners, and writes the minute
  only when it falls on that date and the bob-ledger-tools `taskInstants`
  resolver (`api.taskInstants` v1) reads it back. Without bob-ledger-tools,
  on a recurring line, beside a date the gesture keeps, or where the
  resolver refuses, the line is written date-only, byte for byte as before.
  The `O` line and the snippet are fixed templates in canonical order;
  promote, Task Split, and project seed check or place through the
  resolver.
- bob-plugins requirement writers (a req's `created_at`): the Task Status
  Cycler's `o` / `O` req scaffolds and the `- [` typing assist. When the
  scaffold flushes (leaving insert, blur, or a leaf switch), each new req
  head it wrote is gated once with one flush minute through the
  bob-ledger-tools `api.reqInstants` v1 `gate`; children written under a
  new head stay plain. The Obsidian creation session is the unbroken `O`,
  `Ctrl+[`, `o` chain on the new task: it ends on blur, a leaf or file
  switch, leaving the task block, any other cycler command or open-line
  gesture, or two idle minutes. Without bob-ledger-tools no req is
  stamped, unlike notes, because a client that cannot validate the field
  never writes it. See
  [Task Status Cycler](reference/plugins/task-status-cycler.md#o-and-o-continuation).
- bob-plugins local close writers (`closed_at`): the cycler's local
  status write (the fallback when Obsidian Tasks cannot run its command,
  which also serves counted ranges), transcluded closes, and
  `completeTaskLineText`, which serves complete labels, relation complete,
  and the successor-offer Done; and Navigation Hotkeys' cancel batch,
  which serves counted and link-picker cancels, the decay picker's Cancel
  and Drop, relation cancel, the recommended roll's cancel, and the
  offer-close `cancel` API. All of them write through the shared
  close-field twin (`taskCloseSet`), which strips every `closed_at` first,
  then places `[closed_at:: M]` through the resolver's `place` only when M
  falls on the close date the gesture writes. These writers refuse a
  recurring Done or Cancel; that close goes through
  `api.taskRecur.commitClose`. The cycler samples one clock per gesture; a
  gesture that already stamps a log (the cancel batch's Cancel Log, a decay
  Drop's shared Rotten and Cancel stamp, the offer close, the relation edit)
  uses that stamp's minute. Every reopen through the twin
  (`taskCloseClear`) strips `closed_at`. Without bob-ledger-tools or on
  another day the close is date-only, byte for byte as before.
- bob-plugins Tasks-command closes (`closed_at`): the Bob gestures that
  hand the status write to an Obsidian Tasks set-status command
  (`Ctrl+Enter`, `Alt+]` / `Alt+[` cycling, `completeTaskAtCursor`,
  Pomodoro reopen, and the `^prj` lifecycle fallback). The cycler samples
  one clock just before the command; right after it, one follow-up edit
  places `[closed_at:: M]` through the resolver's `place` on the one row
  Tasks left closed in the requested state, so it lands beside Tasks'
  `completion` or `cancelled` only when the dates agree. A recurring row
  never reaches a Tasks command: these gestures close it through
  `api.taskRecur.commitClose`, which writes the closed occurrence's
  `closed_at` in the same transaction as the spawn. A refused placement
  keeps no earlier minute. A Tasks reopen strips `closed_at`. No date written, a midnight crossing, an
  `onCompletion` delete, or a missing bob-ledger-tools leaves Tasks' bytes.
  A raw checkbox click or the Tasks edit modal runs no Bob code, so it
  still writes no minute and the mark shows the plain day.
- `bob ref create` reading tasks and book births (`created_at`): one
  clock per create run dates and stamps the reading-task birth insert,
  including a born-closed one (its close field stays date-only), and a
  book birth's `^prj` owner and first chapter. Every route of the create
  pipeline carries it: local files, URLs, rereads, collections, meeting
  filings, and `bob prose snapshot` reading copies. A scan, an `xlib/`
  intake drain (a kept or queued create, a `--listen` attach), a capture
  ref job, a Keep link's reading task, an overwrite, a reopen insert,
  Highlights annotation tasks, promotion, and migration stay date-only. An
  untouched book overwrite regenerates the first chapter with the minute it
  was born with. See [Book births](highlights-create.md#book-births).
- Rust close writers (`closed_at`): capture (CLI, Mac Capture, agents,
  and `bob task relate`, which plans through capture) stamps every close
  with the draft's minute through the close pair: `!` completes and every
  embedded subtask they close, complete and cancel labels (a Cancel Log
  entry carries the same minute), Close Card and successor-offer Done and
  Cancel (a blank-reason cancel included), Gmail Task closes confirmed with
  `--mail-close`, and the tasks a live Pomodoro close completes (selected
  tasks and `ended_inside` Event Tasks; a sized close stamps the draft's
  minute, not the session end). A close dated another day than the clock
  (a session closed on yesterday's ledger after midnight), a recurring
  `CloseLink` descendant, and the tasks a past recording (`x=N`) completes
  stay date-only. See [Capture](capture.md#bob-capture).
  `bob projects cancel` stamps the `^prj`, every open resident, and every
  open sub-project `^prj` with the gesture's one minute, the minute of each
  Cancel Log entry it writes. A cascade a later run settles (`bob projects
  sync`, the vault maintenance run, or the lifecycle settle after a capture
  or `bob task relate` cancel of a `^prj`) stamps the rows it takes with
  that run's minute, the moment they cancel. A recurring row cancels in
  place date-only. Task merges (`bob task merge` and capture's
  merge labels, `>` merges, and `<` merge-ins) stamp the retired source
  with the run's minute. Every Rust reopen strips the minute with the date
  it removes: `bob projects reopen` and the project-cancel restore,
  `bob task restore -r`, the Gmail reopen, and a gcal sync reopening a
  moved meeting. The Rust closes that stay date-only are reconstructions:
  gcal sync closes, reconcile's settle of ended off-clock Event Tasks,
  Highlights annotation and PDF checkbox sync, the `bob ref scan` / `sync`
  reading-task checkbox sync, born-closed reference lines, and the tasks a
  past recording completes. See
  [Cancelling a project](projects.md#cancelling-a-project) and
  [Task merge](task-merge.md#2-the-fate-of-everything-a-merge-touches).

The note-stamp gate reads the owning task's `created_at`: a plain note
filed on an existing task in exactly that minute gets no stamp lead, in
capture and when Obsidian finishes a note opened with `o`, `O`, or the
note key. A missing or invalid companion, any other minute, a backdate,
or an agent signer keeps the stamp. See
[A note in its task's birth minute](capture.md#a-note-in-its-tasks-birth-minute)
and the gate vectors in `tests/fixtures/note_stamp/`.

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

- bob-plugins date-mark display: the bob-ledger-tools date marks fold each
  valid companion into its partner's mark (`+ 19:15`, `✓ 19:42`) in Live
  Preview (the exact source line), reading view (the row's source line
  through section info), and Tasks query results (a row line synthesized
  from the rendered row). Every one of them asks the `taskInstants` twin;
  see [Task date marks](date-marks.md#minutes).

A host that has not run `bob plugins sync` since then still runs the old
JavaScript stamper, which writes the stale-host order (P22) that every
reader accepts.

Rust surfaces in place: the [lints](#lints) in `bob freshness` warnings,
`bob task tidy` [repair](#tidy-repair) on open lines, the additive
[JSON](#json) keys, and the `closed_at` tie-break in the closed-only
pickers. Every Rust reopen and re-close strips `closed_at` through the
close pair ([Placement helper](#placement-helper)), and the Highlights PDF
dirty guard reads a stamped close (its `closed_at` beside the date or left
of `#hide`) as a checkbox-only change. Req birth minutes ship readers
first: the additive [requirement JSON](#requirement-readers), clean req
text on every Rust surface, the human `+ {label}`, and the
[requirement repair](#requirement-repair) in `bob task tidy`. Later changes
append their writers here.

Rust req birth-minute writers (a req's `created_at`; the bob-plugins
requirement writers are listed above):

- Rust capture (CLI, Mac Capture, agents) gates every requirement root it
  inserts on an existing task with the draft's one minute: note-less
  `@route+id` requirement groups, the same-line `@route+id [ ] text` form,
  and the authored bullets after an existing-task link. The capture layer
  places the field on each root before `insert_reqs`, which stays
  byte-pure, and the preview (`task_line`, the requirement rows, and
  `task_blocks`) reads the same gated bytes. A root in its owner's creation
  session (a task or `^prj` project note the same draft created), under a
  recurring owner, already carrying the key, or written in the owner's
  exact birth minute stays plain; children never get a field. Requirements
  in a new task's block are creation reqs and stay plain. See
  [Requirement birth minutes](capture.md#requirement-birth-minutes).
- Task merges (`bob task merge` and capture's `>` merges, merge labels, and
  `<` merge-ins) gate the new requirement head S's description becomes on
  T at the merge's one minute, the minute S's `closed_at` gets, against T's
  birth minute. A target the capture draft created (every `<` merge-in)
  keeps the head plain, and S's copied reqs move byte for byte. See
  [Task merge](task-merge.md#2-the-fate-of-everything-a-merge-touches).

The cost on the capture preview lane is O(1) per inserted root: the owner
line the insert already reads gives R and the recurrence test, and the
creation-session check scans the note's original text only when the draft
already created the target.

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
coverage list.

`tests/fixtures/req_instants/vectors.json` pins the
[requirement](#requirements) mode the same way: bob-cli owns it, bob-plugins
copies it byte for byte, and `src/native/req_instants/tests.rs` runs every
case.

| Op | Ids | Checks |
| --- | --- | --- |
| `resolve` | `RI*` | `req_birth` output: the minute or the issue code |
| `place` | `RP*` | `place_req_birth`: the output line and the `refused` code |
| `remove` | `RR*` | `remove_req_birth`: the output line |
| `key_text` | `RK*` | the semantic req text of a node's text |
| `forest` | `RF*` | each req node's valid minute, effective birth minute, and semantic text |
| `gate` | `RG*` | the write gate over a document: R from the parent, the owner's recurrence, and the creation session |

`tests/fixtures/req_instants/README.md` documents the shape and coverage. Display vectors live in
[Task date marks](date-marks.md#conformance-vectors) (DT1–DT11, DN10–DN17,
RV1–RV3, RO3–RO5, T10–T18, RA2, AX1); freshness placement vectors with
companions live in
[Task freshness](freshness.md#9-placement-conformance-examples) (P21–P26)
and [§10b](freshness.md#10b-ub-unblocked-vectors) (UB20).
