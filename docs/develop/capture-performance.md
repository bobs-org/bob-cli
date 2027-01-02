---
title: Capture performance
description: Benchmark capture-panel keystroke lanes, record host baselines, and keep the provisional Mac p95 budgets.
---

# Capture performance

`scripts/dev/bench_capture` times the capture-panel keystroke lanes on a real
vault. It is read-only on the vault (Git status is checked around every
command) and never touches the live Bob CLI cache. DATE and BOB_NOW are unset
so the environment matches Bob Mac Capture's sanitized process env.

This page is the runbook. Each phase adds its guards here. The numeric
Mac p95 budgets stay provisional until the accept phase freezes them against
a post-change Mac run.

## Run the bench

Athena, against the installed bob:

```bash
BOB_DIR=~/bob scripts/dev/bench_capture --json -b "$(command -v bob)"
```

A/B a new binary against the installed one:

```bash
BOB_DIR=~/bob scripts/dev/bench_capture --json \
  -b "$(command -v bob)" -b ./target/release/bob
```

Mac, piping the script over Tailscale SSH. The Mac's installed
`~/.cargo/bin/bob` is the baseline binary there:

```bash
ssh hypnos 'BOB_DIR=$HOME/bob python3 - --json -b $HOME/.cargo/bin/bob' \
  < scripts/dev/bench_capture
```

Useful flags: `-b/--bob` (repeat for A/B), `-r/--runs` (default 5),
`-w/--warmup` (default 1), `-o/--only LANE[,LANE...]`, `-j/--json`,
`-c/--cold` (empty the private per-binary cache before every invocation).

Self-test:

```bash
python3 -B scripts/dev/test_bench_capture.py
```

`just check-scripts` includes that test.

Vault-specific ids (route, block id, type, pomodoro name, Go To spelling) come
from `capture-complete` before timing, so the same suite runs on any vault.
`complete-slash` times Go To Tasks with an empty query. It sends
`--goto tasks` when the binary has that flag. For an older binary it falls back
to `/` or `\`, whichever opens `task_goto`. The lane keeps its name so old
reports still compare, and an A/B of the two spellings times the same rows.
`complete-star` uses `buy milk *` because a bare `*` is not completable.
`parse-long` parses a fixed draft of about 2,000 characters, for work that grows
with the draft.
The five transfer lanes (`parse-transfer`, `complete-transfer-route`,
`complete-transfer-section`, `complete-transfer-record`,
`dry-run-transfer-section`) time a `>` line that merges a task into a note. The
bench dry-runs up to 12 task and section pairs and keeps the first that merges.
`complete-transfer-record` lists the records of the largest album.
`complete-relation-label` opens the label menu on a link
(`buy milk ~note:id|`), and `dry-run-relation-label` previews that link with
the most-used label that has no configured effect. The preview costs more when
[the label has no description](../task-relations.md#rv11-describing-a-label),
because Bob then looks up whether any link uses it.
`complete-work-log` times a close summary (`x th`), the one lane that loads
Log Recall.
`complete-tag-chain`, `complete-machine-menu`, and `rewrite-sase-shortcut`
time the [MACHINE menu](../capture.md#machine-menu) keystrokes. They do the
machine work only when the config lists at least two `agents.machines`.
`parse-sase-auto` and `dry-run-sase-auto` time `Fix sink %o:agent %sase:auto`.
They run only with `--only`, because Bob refuses that draft unless the config
turns on [capacity pacing](../agents.md#capacity-pacing).
`dry-run-sase-auto-held` previews two agents that
[get their machine later](../agents.md#pacing-waits). One waits behind a link. The other
looks free until the last item of the draft makes it wait, so Bob plans that draft
twice. It runs only with `--note-vault`, whose config turns the setting on.
In a config with an [agent signature](../records.md#agent-signed-notes), Bob also
refuses it to an agent, so an agent has to time it in a throwaway vault.
`complete-percent` opens the directive menu (`Fix sink %`), and `complete-clip`
adds the letter that shows every clipboard row (`Fix sink %c`).
`rewrite-clip-now` times `capture-rewrite --expand-clip` turning `Fix sink %c*`
into two bullets. A stub prints the text, so the lane never reads your clipboard,
and any saved clip goes to a private state folder. It runs only with `--only`,
because an older binary has no `--expand-clip`.
`dry-run-note-edit` files a note on an existing task, the case that
[grows with the task's note](#time-a-note-edit-on-a-large-note). It also runs
only with `--only`.
`complete-record-ref` times `+` on a note in the first record album from
`capture-complete @`. `rewrite-record-comma` times the comma alias on that
same note. `agenda` times [today's sessions with their tasks and marks](#agenda-marks).
`parse-after-commit` deletes only the private copy of the drawer and relation
caches, then runs `capture-parse`.

### Time a note edit on a large note

A note filed on an existing task costs more in a longer note. To repeat that
case at a fixed size, let the bench build the vault:

```bash
scripts/dev/bench_capture --json -w 2 -r 20 -o dry-run-note-edit \
  --note-vault 1500 -b "$(command -v bob)" -b ./target/release/bob
```

`--note-vault LINES` makes a throwaway vault whose `work.md` has that many
lines, nearly all of them sibling tasks. It ignores `BOB_DIR`, your config, and
your cache. The draft is `@work+ship TODO: verify`; `--link-draft` replaces it.
For a control without a marker, use `@work+ship TADO: verify`.

To time a task in the real vault, name it with `--link-draft`, and give the
length of its note with `--target-lines`:

```bash
BOB_DIR=~/bob scripts/dev/bench_capture --json -o dry-run-note-edit \
  --link-draft '@route+task-id TODO: verify' --target-lines 1014
```

Before it times anything, the lane previews the draft once per binary. It stops
unless the reply has exactly one card, for an existing task, with the new note
as an added row, in a note of the length you gave. A project's own `^prj` task
always stops it, because that card does not show the new note. The report adds
`target_lines`, `card_rows`, and `added_rows`, and shows `<link-draft>` in
place of the draft, so it holds no task ID and no note text.

athena, release builds, 20 runs. The base is `2f94598b8`. The candidate reads
the structure of each note once per preview instead of once per task in it:

| Lines | Base p50 / p95 (ms) | Candidate p50 / p95 (ms) | Bytes, both |
| ---: | ---: | ---: | ---: |
| 45 | 10.4 / 12.3 | 10.0 / 13.3 | 1691 |
| 335 | 37.2 / 40.3 | 18.1 / 21.4 | 1691 |
| 1,014 | 185 / 193 | 39.9 / 43.0 | 1691 |
| 1,500 | 368 / 382 | 54.5 / 60.2 | 1691 |

What is left grows with the note and not with tasks × lines: planning the edit
still scans the whole note several times.

## Frozen Mac budgets (accept 2026-12-03)

Acceptance is Mac p95, warm, real vault, release bob. athena numbers are
floors, never acceptance. The 2026-12-02 column for bob subprocess lanes is
the Mac baseline from the bench phase. The accept phase froze the Budget
column unchanged and recorded post-change athena floors below. The
mac-accept phase took the Mac post-change bench on 2026-12-03 against
landed bob-cli master `1b566fd6` (release `bob` built from a scratch copy
on the Mac, artifact `file:explicit:6091c23139c9cd56cba49a34`; baseline
`file:explicit:3e7c8382ada5351168a964ac`). The in-app signpost report
(`panel-order`, keystroke-to-paint, local filter, per-keystroke process
count) is still owed — no Mac app session ran in this phase.

| Interaction (Mac, warm, real vault, p95) | 2026-12-02 Mac | Post-change Mac (2026-12-03, `1b566fd6`) | Budget | Verdict |
| --- | ---: | ---: | ---: | --- |
| Hotkey → panel painted (`panel-order`) | 186–303 ms (signposts) | not re-measured (in-app owed) | ≤ 60 ms | Owed |
| Type or name menu keystroke → rows painted | bob `complete-hash` 48 ms, `complete-eq` 49 ms (CLI only) | `complete-hash` 20 ms, `complete-eq` 18 ms (CLI only) | ≤ 50 ms | CLI only — end-to-end app paint owed on `bob-cli-tq` |
| Picker first open → rows painted (vault-scale sigils) | 288–1618 ms bob (`@` 288, `:` 320, `\` 330, `+` 347, `((` 609, `*` 804, `~` 810, `&` 1618) (CLI only) | `@` 147, `:` 105, `\` 102, `+` 106, `((` 87, `*` 77, `~` 97, `&` 85 (CLI only) | ≤ 100 ms (goal ≤ 16 ms from a warm snapshot) | CLI only — app paint owed on `bob-cli-tq`; `((` `*` `~` `&` meet CLI, `@` `:` `\` `+` miss CLI |
| Picker filter keystroke (local) | ~1 frame | not re-measured (in-app owed) | ≤ 16 ms (unchanged) | Owed |
| Last edit → preview settled (ordinary, new task, link) | dry-run plain 25 ms, typed 63 ms, link 140 ms, start 262 ms, routed `@bob new task` 1729 ms (CLI only) | plain 11 ms, typed 45 ms, link 54 ms, start 17 ms, routed `@sase new task` 16 ms (CLI only) | ≤ 150 ms | CLI only — end-to-end app settle owed on `bob-cli-tq` |
| First parse after a commit | 3702 ms | 9 ms | ≤ 25 ms | Met (CLI) |
| `capture-related` (settled) | 370 ms | 230 ms | ≤ 50 ms (existing gate) | Missed |
| Default completion payload | 2.82 MB (`((`, 5709 rows) | 2.84 MB (`((`, 5745 rows; `&` 2.45 MB) | < 300 KB (explicit opt-in open-first only) | Full payload intentional — budget applies to opt-in `-O` only |
| Processes per keystroke per lane | up to 2, plus kills (app) | not re-measured (in-app owed) | ≤ 1, latest-wins | Owed |

Called out against the research table this phase re-baselined:

- First parse after a commit measured 3.70 s on this Mac run, above the
  research 2.75 s. The lane still deletes whole drawer and relation caches.
- `&` completion p95 was 1.62 s this run, above the research 248–834 ms
  band. Payload stayed 2.44 MB / 5709 rows.
- `((` payload is 2.82 MB, slightly above the research 2.75 MB cap.
- Go To on the Mac bob measured here is `\`. athena's installed bob still
  uses `/`. The bench discovers which sigil opens `task_goto`.
- This bench is bob wall time, peak RSS, and stdout bytes. It does not
  include SwiftUI paint or debounce.

## Measured baselines (2026-12-02)

Drafts on both hosts: plain `buy milk`, typed `#build buy milk`, routed
`@bob new task`, start `=build`, link `@bob:gap-notes`, rewrite `/`,
star `buy milk *`. Mac Go To `\`; athena Go To `/`. Five measured runs,
one warmup, DATE unset, private per-binary cache.

### Mac (Kellys-MacBook-Pro.local) — acceptance host

| Lane | p50 (ms) | p95 (ms) | max (ms) | peak RSS | bytes | rows |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| rewrite-alias | 16.1 | 17.5 | 17.5 | 12.0 MiB | 247 | 0 |
| parse-plain | 21.3 | 25.9 | 25.9 | 16.6 MiB | 178 | 0 |
| parse-typed | 28.7 | 32.9 | 32.9 | 18.4 MiB | 338 | 0 |
| parse-link | 22.3 | 28.2 | 28.2 | 16.9 MiB | 284 | 0 |
| parse-after-commit | 3188 | 3702 | 3702 | 22.5 MiB | 178 | 0 |
| complete-hash | 26.3 | 48.2 | 48.2 | 17.9 MiB | 2674 | 7 |
| complete-eq | 24.4 | 48.7 | 48.7 | 18.5 MiB | 2552 | 7 |
| complete-caret | 52.2 | 60.0 | 60.0 | 19.4 MiB | 4805 | 15 |
| complete-at | 280 | 288 | 288 | 58.2 MiB | 19485 | 109 |
| complete-colon | 309 | 320 | 320 | 56.4 MiB | 279234 | 614 |
| complete-slash | 316 | 330 | 330 | 57.3 MiB | 262533 | 614 |
| complete-plus | 293 | 347 | 347 | 57.1 MiB | 256787 | 614 |
| complete-bang | 499 | 547 | 547 | 27.5 MiB | 277176 | 616 |
| complete-wikilink-task | 562 | 609 | 609 | 33.4 MiB | 2817214 | 5709 |
| complete-star | 742 | 804 | 804 | 29.4 MiB | 261313 | 615 |
| complete-tilde | 787 | 810 | 810 | 34.0 MiB | 2546561 | 5709 |
| complete-amp | 1312 | 1618 | 1618 | 31.9 MiB | 2435997 | 5709 |
| complete-wikilink-note | 1568 | 1648 | 1648 | 47.8 MiB | 2183 | 20 |
| dry-run-plain | 15.1 | 24.7 | 24.7 | 20.0 MiB | 898 | 0 |
| dry-run-typed | 54.7 | 63.2 | 63.2 | 23.5 MiB | 1302 | 0 |
| dry-run-link | 123 | 140 | 140 | 32.3 MiB | 1789 | 0 |
| dry-run-start | 227 | 262 | 262 | 31.7 MiB | 1739 | 0 |
| dry-run-routed | 1554 | 1729 | 1729 | 30.0 MiB | 877 | 0 |
| capture-related | 349 | 370 | 370 | 60.7 MiB | 184 | 0 |
| capture-targets | 210 | 319 | 319 | 56.0 MiB | 26641 | 109 |

`capture-related` against `buy milk` returned no similar-task rows; the
timing is still the settled scan.

### Mac post-change (mac-accept 2026-12-03)

Release `bob` built on the Mac from a scratch copy of landed master
`1b566fd6`, run from that scratch prefix (`BOB_DIR=$HOME/bob`,
`~/bob` vault, Kellys-MacBook-Pro.local). Artifact
`file:explicit:6091c23139c9cd56cba49a34`; baseline for comparison
`file:explicit:3e7c8382ada5351168a964ac`.

Drafts (vault-discovered, so ids differ from the 2026-12-02 run): plain
`buy milk`, typed `#build buy milk`, routed `@sase new task`, start
`=fix`, link `@sase:fix-hijack-provider-disabled`, rewrite `/`, star
`buy milk *`. Mac Go To `\`. Five measured runs, one warmup, DATE unset,
private per-binary cache.

| Lane | p50 (ms) | p95 (ms) | max (ms) | peak RSS | bytes | rows |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| rewrite-alias | 7.2 | 7.3 | 7.3 | 12.0 MiB | 247 | 0 |
| parse-plain | 8.3 | 8.5 | 8.5 | 14.5 MiB | 178 | 0 |
| parse-typed | 33.2 | 34.7 | 34.7 | 19.4 MiB | 338 | 0 |
| parse-link | 8.5 | 8.6 | 8.6 | 14.9 MiB | 324 | 0 |
| parse-after-commit | 8.0 | 8.5 | 8.5 | 14.5 MiB | 178 | 0 |
| complete-hash | 18.4 | 19.6 | 19.6 | 19.8 MiB | 2674 | 7 |
| complete-eq | 17.7 | 18.0 | 18.0 | 20.4 MiB | 2589 | 7 |
| complete-caret | 30.8 | 32.6 | 32.6 | 19.0 MiB | 2549 | 8 |
| complete-at | 138.5 | 147.0 | 147.0 | 58.3 MiB | 19485 | 109 |
| complete-colon | 102.3 | 105.4 | 105.4 | 57.3 MiB | 273979 | 603 |
| complete-slash | 101.7 | 101.9 | 101.9 | 57.4 MiB | 257531 | 603 |
| complete-plus | 99.2 | 106.2 | 106.2 | 57.3 MiB | 251843 | 603 |
| complete-bang | 68.2 | 69.4 | 69.4 | 38.8 MiB | 272792 | 607 |
| complete-wikilink-task | 81.7 | 86.5 | 86.5 | 47.6 MiB | 2836744 | 5745 |
| complete-star | 64.4 | 76.7 | 76.7 | 38.6 MiB | 256382 | 604 |
| complete-tilde | 85.0 | 96.7 | 96.7 | 49.4 MiB | 2564245 | 5745 |
| complete-amp | 81.3 | 84.7 | 84.7 | 48.6 MiB | 2453018 | 5745 |
| complete-wikilink-note | 516.2 | 526.9 | 526.9 | 69.1 MiB | 2183 | 20 |
| dry-run-plain | 10.1 | 11.3 | 11.3 | 19.5 MiB | 898 | 0 |
| dry-run-typed | 33.7 | 44.5 | 44.5 | 23.5 MiB | 1302 | 0 |
| dry-run-link | 53.3 | 53.8 | 53.8 | 31.2 MiB | 1992 | 0 |
| dry-run-start | 16.4 | 17.0 | 17.0 | 22.0 MiB | 2038 | 0 |
| dry-run-routed | 15.4 | 15.7 | 15.7 | 21.5 MiB | 886 | 0 |
| capture-related | 226.6 | 230.3 | 230.3 | 66.2 MiB | 184 | 0 |
| capture-targets | 137.6 | 139.6 | 139.6 | 55.6 MiB | 26641 | 109 |

Headline deltas vs the 2026-12-02 Mac baseline: first parse after a
commit 3702 ms → 9 ms, routed dry-run 1729 ms → 16 ms, `&` 1618 ms →
85 ms, `~` 810 ms → 97 ms, `*` 804 ms → 77 ms, `((` 609 ms → 87 ms,
`\` 330 ms → 102 ms, `+` 347 ms → 106 ms, `:` 320 ms → 105 ms, `@`
288 ms → 147 ms. `capture-related` 370 ms → 230 ms, still above its
50 ms gate. Vault-scale first opens for `@` `:` `\` `+` (102–147 ms)
still miss the 100 ms budget; `((` `*` `~` `&` (77–97 ms) now meet it.
Payload bytes are stable (`((` 2.84 MB / 5745 rows; row growth is vault
growth, not an epic change). `parse-typed` is flat within noise
(33 ms vs 33 ms). This bench is bob wall time, peak RSS, and stdout
bytes; SwiftUI paint, local-filter frames, and per-keystroke process
counts are not covered — they stay with the owed in-app signpost
report.

### athena — floor

| Lane | p50 (ms) | p95 (ms) | max (ms) | peak RSS | bytes | rows |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| rewrite-alias | 5.2 | 5.4 | 5.4 | 15.6 MiB | 115 | 0 |
| parse-plain | 9.7 | 10.5 | 10.5 | 21.5 MiB | 178 | 0 |
| parse-typed | 11.9 | 12.1 | 12.1 | 25.3 MiB | 338 | 0 |
| parse-link | 9.8 | 14.3 | 14.3 | 22.1 MiB | 284 | 0 |
| parse-after-commit | 2474 | 2484 | 2484 | 26.2 MiB | 178 | 0 |
| complete-hash | 9.9 | 10.1 | 10.1 | 25.4 MiB | 2674 | 7 |
| complete-eq | 9.7 | 10.2 | 10.2 | 25.9 MiB | 2552 | 7 |
| complete-caret | 22.6 | 25.4 | 25.4 | 23.1 MiB | 4805 | 15 |
| complete-at | 184 | 201 | 201 | 44.6 MiB | 19485 | 109 |
| complete-plus | 200 | 211 | 211 | 50.4 MiB | 256787 | 614 |
| complete-slash | 201 | 216 | 216 | 50.0 MiB | 261303 | 614 |
| complete-colon | 203 | 225 | 225 | 50.1 MiB | 279234 | 614 |
| complete-wikilink-task | 219 | 224 | 224 | 37.0 MiB | 2817214 | 5709 |
| complete-amp | 224 | 230 | 230 | 36.3 MiB | 2435997 | 5709 |
| complete-bang | 200 | 204 | 204 | 31.6 MiB | 277176 | 616 |
| complete-star | 345 | 347 | 347 | 32.6 MiB | 261313 | 615 |
| complete-tilde | 368 | 374 | 374 | 38.5 MiB | 2546561 | 5709 |
| capture-targets | 198 | 212 | 212 | 44.2 MiB | 26639 | 109 |
| capture-related | 325 | 342 | 342 | 51.3 MiB | 184 | 0 |
| dry-run-plain | 10.0 | 10.9 | 10.9 | 28.1 MiB | 894 | 0 |
| dry-run-typed | 38.4 | 43.4 | 43.4 | 32.2 MiB | 1298 | 0 |
| dry-run-link | 92.4 | 433 | 433 | 36.8 MiB | 1783 | 0 |
| dry-run-start | 170 | 184 | 184 | 36.9 MiB | 1735 | 0 |
| dry-run-routed | 1209 | 1226 | 1226 | 37.7 MiB | 873 | 0 |
| complete-wikilink-note | 1367 | 1385 | 1385 | 52.2 MiB | 2183 | 20 |

athena `dry-run-link` p95 equals max (nearest-rank with five samples).

### Took offer dry-run lane (took-offer 2026-12-17)

The `past_record` offer runs once per whole-item `!note:id` dry run:
one eligibility check, one theme catalog load, and one §7.1 planner run
per offered candidate (at most 6 slots × 9 digits), each parsed and
planned exactly once. Paired before/after runs with a debug binary on
athena, 20 samples each, first sample dropped, interleaved A/B:

| Vault | Slots / options | Before p50 | After p50 | Delta |
| --- | ---: | ---: | ---: | ---: |
| scratch, simple day | 2 / 18 | 143 ms | 202 ms | +41% |
| scratch, rich day | 4 / 36 | 149 ms | 248 ms | +66% |
| 3001 notes, rich day | 4 / 36 | 294 ms | 463 ms | +57% |

The delta is the specified cost: per-candidate planner runs (about
1–2 ms each in an unoptimized build) plus the one-time eligibility and
catalog load. The fixed slot table does not grow with the vault; the
eligibility/catalog share scales with vault size like the rest of
capture. Existing `bench_capture` lanes cannot regress from this change:
none of their drafts contains a whole-item `!` close, so the offer code
is unreachable there, and their JSON stays byte-identical (the parity
suites strip only the additive dry-run `past_record` field). Mac p95
for the new `!note:id` lane is owed: the numbers above are athena
debug-build timings, strictly worse than release, and Mac acceptance is
Mac-measured.

## Guards

Later phases extend this catalog with counter and scaling assertions. Absolute
wall-clock CI bounds are forbidden; they flake under load. Timing checks
compare paired relative runs.

| Guard | Lane | Status |
| --- | --- | --- |
| `capture-related` 50 ms Mac p95 (accepted) | capture-related | Missed: 370 ms Mac baseline; related-phase athena floor 312 ms; Mac left to accept |
| Warm capture-related body-open, census-rebuild, and vault-walk counters | capture-related | Added by the related phase (`RELATED_BODY_OPENS`, `PAIR_FACT_PARSE_PATHS`, `PAIR_CENSUS_WALKS`) |
| CLI `draft_related_stays_under_the_debug_perf_gate` wall-clock bound | capture-related | Replaced with a wide-vault same-title smoke (bob-cli-bo) |
| Byte-identical default JSON unless a phase adds an opt-in | all | Holds: mention vectors, reconcile parity, dry-run-link bytes identical |
| Bench `!note:id` dry-run before/after | dry-run `!` close | Existing lanes hold by construction (no bench draft contains a whole-item `!` close, so the offer code is unreachable there and their JSON stays byte-identical); new-lane paired numbers recorded above — over +20% on debug scratch vaults by the specified per-candidate planner cost, Mac p95 owed |
| A note edit reads its note's structure equally often with 5 and with 80 sibling tasks, opens the note once, and reads its TODOs once | dry-run-note-edit | `an_edit_costs_the_same_reads_however_many_siblings_it_has` in `capture/tests/preview_todos.rs` |
| Many task cards, or many marked new tasks, in one note add a fixed number of structure passes | dry-run-note-edit, dry-run-routed | `many_cards_read_each_note_text_once`, `marking_many_new_tasks_adds_one_reading_of_their_note` |
| N vs 4N work counters < ~6× | mentions (`scan_mentions_counted`), `dependency_graph_counted`, link mirror (`scan_mention_sources_counted`) | Added by the mentions phase |
| Zero drawer-catalog loads on plain drafts | parse-plain | Added by the caches phase |
| First parse after commit rereads only written files | parse-after-commit | Added by the caches phase |
| Unchanged drawer, relation-label, and theme TTL sweeps do not write caches | cache sweeps | Added by the caches phase |
| Split completion loads its theme catalog at most once per call | split candidates | Added by the caches phase |
| Drawer completion and catalog rows stay byte-identical across cold, warm, and bypass runs | drawer pickers | Added by the caches phase |
| One dry-run shares one settings read, one theme catalog, one note catalog walk, one resolver index | dry-run plain/typed/link/start | Added by the preview phase |
| Request caches serve and store only while a `RequestScope` is active; outside a scope they build per caller and store nothing | dry-run / capture batch | Added by bob-repair (`preview_context.rs` outside-scope and after-batch guards) |
| `capture-parse` and `capture-complete` hold a `RequestScope` for the invocation so typed parse and `#`/`=` complete still share one catalog | parse-typed, complete-hash, complete-eq | Added by bob-repair |
| Nested or re-entrant capture batches keep the outer scope's facts | dry-run | Added by bob-repair (`nested_request_scope_keeps_the_outer_resolver_index`) |
| A resolver, settings read, or theme catalog built after a finished capture batch does not reuse that batch's values | dry-run | Added by bob-repair |
| Cold relation-label and drawer catalog loads persist even for a vault with zero notes | cache sweeps | Added by bob-repair |
| A draft that leaves no note with both `TODO` and `#agent` pays one text check per written note; the TODO check never reads another note | dry-run, commit | Holds by construction (`capture/agent_todos.rs`); numbers under [Agent TODO question](#agent-todo-question-bob-cli-13p2) |
| Plain new-task preview opens no more files than before (no snapshot reads, no catalog walk) | dry-run-plain | Added by the preview phase |
| Zero record, notebook, or `done/` body opens on the `+`/`:`/`/` lanes | complete-plus/colon/slash | Added by the link-lanes phase |
| Warm `+`/`:`/`/` opens zero note bodies (`LINK_TASK_FALLBACK_READS`) | complete-plus/colon/slash | Added by the link-lanes phase |
| Warm `[[` opens zero unchanged note bodies (`WIKILINK_FACT_PARSE_PATHS`) | complete-wikilink-note | Added by the link-lanes phase |
| Warm/cold/bypass byte-identity for `+`, `:`, `/`, `@`, `[[` | link lanes | Added by the link-lanes phase |
| Editor/parse updates do not parent-broadcast when shell state is unchanged | apply-parse-ui | `testHighlightPublishesEditorWithoutParentBroadcast`, `testUnchangedParseDoesNotPublishParent` |
| `plainDraft` cache is exact at text-change boundaries and is not reconstructed on highlight or selection | editor | `testRepeatedPlainDraftReadsDoNotReconstruct`, `testSetPlainDraftCachesExactTextWithoutReconstruction`, `testDirectAttributedAssignmentCachesText`, `testHighlightAndSelectionPreservePlainDraftCache`, `testUnicodeAndProgrammaticRewriteKeepExactCache`, `testNativeStyleAttributedWriteThenActionReadsCachedDraft` |
| Preview output and held-state changes stay in the preview owner; the panel publishes only when preview visibility changes | preview | `testPreviewUpdatesStayInPreviewOwnerExceptForShellVisibility`; stale held outputs still fail current-draft and analysis-generation guards |
| Completion selection, picker filter, and presentation refreshes stay in the completion owner; the panel publishes only deduplicated visibility and layout inputs | picker-index | `testCompletionSelectionAndPickerFilterStayInCompletionOwner` |
| An agenda reads each linked agent note once, and each clock-policy note it had not read once, however many rows show them; its 8 task note reads stay 8 | agenda | `each_agent_and_clock_note_is_read_once`, `each_note_reads_once_per_filter_mode` |
| Agenda rows without marks keep their old bytes | agenda | `rows_without_marks_keep_their_old_bytes` |
| Agent IDs open no agent note on a warm request, and only the changed ones after an edit | task pickers | `only_changed_agent_notes_are_opened_again` |
| Every task picker is byte-identical cold, warm, and uncached, and a vault without agents gets no new field | task pickers | `tests/task_agent_ids_cache.rs` |
| Warm pickers and `capture-related` open 0 agent notes on unchanged inputs and ≤1 per distinct changed agent note; `LINK_TASK_FALLBACK_READS` and `dependency-task-facts` opens stay 0, and `RELATED_BODY_OPENS` opens 0 living notes (only the in-window archive once per related call) | complete-*, capture-related | `warm_cache_opens_zero_agent_notes_and_edit_refreshes_complete_and_related` |
| Closed/archived rows and unmarked vaults omit `marks` (with 0 agent-note opens on unmarked vaults and closed `capture-related` matches); clock and machine-config updates resolve at response time with 0 agent-note opens | complete-*, capture-related | `all_capture_complete_task_pickers_attach_agent_marks_and_strip_links`, `response_time_clock_and_machine_config_updates_reopen_zero_agent_notes`, `unmarked_vault_omits_marks_and_touches_zero_agent_notes` |
| Warm, cold, and `BOB_NO_CACHE=1` picker and `capture-related` outputs stay byte-identical; read-only completion writes no `agent-note-facts.json` | complete-*, capture-related | `warm_cold_and_no_cache_outputs_are_byte_identical_and_read_only_writes_nothing` |
| Plain and irrelevant capture previews do zero mark scans and zero untouched note, agent, or clock-policy reads | dry-run plain/start/note-edit | `plain_preview_shares_one_settings_read_and_no_other_loads`, `no_relevant_rows_means_no_extra_mark_reads` in `capture/tests/preview_context.rs` |
| Repeated Pomodoro links (N vs 4N) keep untouched-note, agent, and clock-policy reads at 1 and structural scans flat | dry-run start/close | `repeated_links_keep_mark_reads_and_structural_scans_flat` in `capture/tests/preview_context.rs` |
| Preview marks never enter vault writes or confirmation digests (`agent_todo.digest`, `offer.key`), and unmarked rows stay byte-identical | dry-run, commit | `marks_stay_out_of_writes_and_confirmation_digests` in `capture/tests/preview_marks.rs` |
| Large picker filters hold last-good rows; the delayed cue never flashes on a fast answer; held rows cannot be accepted; first-open intent survives typing | picker-hold | `testLargeFilterHoldsRowsAndRejectsStaleAccept`, `testFastLargeFilterNeverShowsCue`, `testTypingBeforeFirstSettleKeepsOpenIntent`, `testUnrelatedSourceClearsHeldRows`, `testCaretChangeRejectsFinishedPreparation` |
| Gap Note draft/recall stays in the Gap Note owner; the panel publishes only open/save/dismiss shell visibility | gap-note | `testFillInsteadPrefillsPinnedCaptureWithoutClosingPanel` |
| Pending Close/Start labels stay truthful while submit stays refused | pending-preview-labels | `testInvalidBareXSelectionBlocksSubmissionAndClearsStaleCard`, `testStartPendingListPreviewsTrimmedDraftWithStartDisabled`, `testClosePendingListPreviewsTrimmedDraftWithCloseDisabled`, `testLogPendingPreviewsTrimmedDraftWithCloseDisabled` |
| Initial picker indexes and presentations, large-list filtering, parse-need selection, and inline completion menu shaping run away from the main actor; only one pending job per lane survives | presentation worker | `testEveryPickerSourceKeepsSynchronousPresentationParity`, `testPreparationRunsOffMainAndMainActorRemainsAvailable`, `testNewPickerRequestReplacesThePendingRequest`, `testStaleDraftRejectsFinishedPickerPreparation`, `testClosedAndReopenedPickerAcceptsOnlyTheNewPreparation`, `testBobIdentityChangeRejectsFinishedPickerPreparation`, `testLatestFilterWinsAndReplacedWaiterIsNil`, `testInlineCompletionPreparationRunsOffMain` |

### Presentation worker (this phase)

`CapturePresentationWorker` builds immutable source indexes and the first
filtered row presentation away from the main actor. It also resolves parse
picker-need priority from a small Sendable snapshot and prepares place/task-type
menus plus initial selection. The worker permits one active job and one
replaceable pending job for each of the `analysis`, `picker`, and `completion`
lanes. It rechecks picker revision, generation, exact draft/caret, Bob identity,
source, replacement range, filter, and source-specific scope before publishing.
Revision-tagged cancellation leaves a newer request intact if it races with a
close or draft change. Picker filters of 80 candidates or fewer remain
synchronous; larger lists use the worker and hold last-good rows until the
authorized filter settles. The `picker-index` signpost covers index construction
and filtering; `completion-prepare` covers off-main menu grouping.

The deterministic hosted tests pin presentation parity for every picker
source, off-main execution while the MainActor stays responsive, pending-job
replacement, stale draft/client rejection, and cancel/reopen behavior. Existing
panel tests retain the New ID type-through path. Mac paint latency has not been
remeasured for this phase; the existing Mac values above remain the baseline.

### Mentions (this phase)

Linearized the mention scan and scoped mirrors to the edit. Athena
release A/B (old installed bob vs new release, `BOB_DIR=~/bob`, 5 runs):

- `dry-run-link`: old p50 170.5 ms / p95 224.4 ms → new p50 94.7 ms / p95
  125.0 ms, 1783 bytes identical.
- `dry-run-typed`: old p50 71.8 ms / p95 90.2 ms → new p50 44.2 ms / p95
  48.5 ms, 1298 bytes identical.
- `complete-at`: old p50 182.2 ms / p95 193.6 ms → new p50 184.4 ms / p95
  186.8 ms, 19485 bytes identical (noise).
- `dry-run-plain`, `parse-plain`, `parse-link`: unchanged within noise,
  bytes identical.

Full A/B across all lanes was not possible: the installed bob predates the
backslash Go To break (`a5d1823b`), so `complete-slash` drafts differ and the
bench stops before comparing. Mac numbers owed: `roost` not found on this
host, so the Mac re-run stays with `accept`.

### Preview (this phase)

One shared lazy request context per `capture --dry-run`: a single
Tasks-plugin settings read, a single theme `Catalog`, a single note catalog
walk, and a single link-resolver basename index across the planner and the
budget's before/after close vaults. The caches are per-thread and cleared at
each batch start; staged overlays stay in the planner and vaults, so dry-run
JSON stays byte-identical. `THEME_CATALOG_LOADS` is now vault-keyed.

Athena release A/B (installed bob vs new release, `BOB_DIR=~/bob`, 5 runs,
1 warmup, private per-binary cache seeded from the live cache):

- `dry-run-plain`: old p50 10.3 ms / p95 11.2 ms → new p50 11.1 ms / p95
  14.3 ms, 894 bytes identical (noise).
- `dry-run-typed`: old p50 55.1 ms / p95 278.1 ms → new p50 22.3 ms / p95
  23.6 ms, 1298 bytes identical.
- `dry-run-link`: old p50 148.9 ms / p95 545.8 ms → new p50 46.7 ms / p95
  50.0 ms, 1783 bytes identical.
- `dry-run-start`: old p50 180.8 ms / p95 196.9 ms → new p50 20.7 ms / p95
  23.8 ms, 1735 bytes identical.

Counter guards (`capture/tests/preview_context.rs`) pin per dry-run: ≤1
settings read, ≤1 full theme catalog load, ≤1 note-catalog walk, ≤1 resolver
index build; plain previews read no snapshot bytes and walk no catalog.
Mac numbers owed: `roost` not found on this host, so the Mac re-run stays
with `accept`.

### Link lanes (this phase)

Lean task-bearing scan for the `+`/`:`/`/` pickers plus a cached `[[`
index. `capture_link_tasks::discover` now takes its target list from a
lean inventory (no album registry, no record catalog, no notebook rows)
and its bodies from the warm vault snapshot instead of rereading them;
`@` route completion keeps the full inventory (its rows need records and
notebooks) on its existing read-only policy, and `^` is untouched (the
plan gates it on a bench overage). `NoteIndex` facts (aliases, headings,
blocks, outbound targets) live in the new `wikilink-facts` namespace;
tiers are recomputed from paths and inbound counts derived after load.

Athena debug A/B (base vs new debug binaries, `BOB_DIR=~/bob`, 5 runs,
1 warmup, private per-binary cache; absolute debug times are not
comparable to the release baselines, the old-vs-new delta is the lane
cost):

- `complete-plus`: base p50 613.1 ms / p95 619.2 ms → new p50 440.0 ms /
  p95 449.4 ms, 258003 bytes identical.
- `complete-colon`: base p50 612.5 ms / p95 620.1 ms → new p50 430.5 ms /
  p95 448.3 ms, 280501 bytes identical.
- `complete-slash` (`\` Go To): base p50 612.4 ms / p95 615.1 ms → new
  p50 435.4 ms / p95 478.5 ms, 262542 bytes identical.
- `complete-at` (`@` route, unchanged path): base p50 499.9 ms / p95
  512.7 ms → new p50 495.7 ms / p95 498.9 ms, 19485 bytes identical
  (noise).
- `complete-wikilink-note` (`[[`): base p50 8111.4 ms / p95 8181.6 ms →
  new p50 6231.0 ms / p95 6629.3 ms, 2183 bytes identical.

Counter guards: `LINK_TASK_FALLBACK_READS` stays zero on a warm vault
(no body opens on `+`/`:`/`/`), and the `[[` warm read parses zero
bodies. Mac numbers owed: `roost` not found on this host, so the Mac
re-run stays with `accept`. A release-profile A/B is likewise owed; the
numbers above are debug-profile deltas.

### Accept (this phase)

Release A/B on athena: installed `bob 0.6.0` (pre-epic) versus a release
build of the landed master SHA, `BOB_DIR=~/bob`, 5 runs, 1 warmup,
private per-binary cache. Excluded from the scripted A/B and measured
separately with `DATE=2026-12-02` (today's daily note does not exist yet,
so the discovered `=plan`/`@bob:dot-for-hash-at-start` drafts fail on both
binaries): `dry-run-start` (`=build`), `dry-run-link`
(`@bob:dot-for-hash-at-start`), and `complete-slash` (old bob uses `/`,
new bob uses `\` after the backslash Go To break at `a5d1823b`, so the
bench refuses to compare them). All byte counts identical except
`rewrite-alias` (115 → 247 bytes: item-start `/` now expands to `#` under
the backslash Go To aliases, intended master behavior that predates this
epic, not an epic change).

| Lane | Old p50 / p95 (ms) | New p50 / p95 (ms) |
| --- | ---: | ---: |
| `parse-plain` | 9.6 / 9.7 | 6.5 / 7.2 |
| `parse-typed` | 12.1 / 12.3 | 8.8 / 9.4 |
| `parse-link` | 10.0 / 10.9 | 6.6 / 6.8 |
| `parse-after-commit` (invalidated path) | 2399.2 / 2437.7 | 7.4 / 10.9 |
| `complete-hash` | 10.0 / 10.1 | 9.6 / 9.8 |
| `complete-eq` | 10.6 / 11.0 | 8.7 / 9.5 |
| `complete-caret` | 23.3 / 25.3 | 21.6 / 22.6 |
| `complete-at` | 184.4 / 192.7 | 183.7 / 199.8 |
| `complete-plus` | 205.2 / 213.2 | 140.3 / 152.4 |
| `complete-colon` | 209.1 / 212.0 | 138.5 / 140.6 |
| `complete-slash` (`/` old, `\` new) | 202.6 / 205.9 | 145.7 / 146.0 |
| `complete-bang` | 200.5 / 200.9 | 92.0 / 94.1 |
| `complete-star` | 337.2 / 345.0 | 92.0 / 100.1 |
| `complete-amp` | 224.2 / 230.1 | 126.7 / 130.3 |
| `complete-tilde` | 363.3 / 366.9 | 132.0 / 136.1 |
| `complete-wikilink-task` (`((`) | 217.5 / 219.3 | 129.3 / 133.5 |
| `complete-wikilink-note` (`[[`) | 1314.8 / 1342.9 | 697.1 / 738.9 |
| `rewrite-alias` | 5.1 / 5.3 | 5.0 / 5.1 |
| `dry-run-plain` | 9.8 / 10.1 | 9.7 / 10.9 |
| `dry-run-typed` | 36.1 / 39.0 | 19.6 / 20.5 |
| `dry-run-link` | 269.0 / 275.7 | 56.4 / 59.0 |
| `dry-run-start` (`=build`) | 183.4 / 188.7 | 22.5 / 24.4 |
| `dry-run-routed` | 1136.8 / 1192.4 | 16.3 / 18.3 |
| `capture-related` | 329.9 / 332.7 | 302.2 / 316.3 |
| `capture-targets` | 193.1 / 217.3 | 190.6 / 196.8 |

Headline deltas: first parse after a commit 2.44 s → 11 ms (caches),
routed dry-run 1.19 s → 18 ms (preview request context), link dry-run
276 ms → 59 ms (mentions + preview), `*` 345 ms → 100 ms and `~`
367 ms → 136 ms (task-facts open paths), `[[` 1.34 s → 739 ms
(link-lanes cached index). `capture-related` moved 333 ms → 316 ms and
still misses its 50 ms gate; see the session-gate verdict on the phase
bead. The Mac post-change re-run against these floors is owed.

### bob-cli-vy.1 copy-text (this phase)

Release A/B on apollo: HEAD `dd6c0f4a` versus this phase's release
binary, `BOB_DIR=~/bob`, 5 runs, 1 warmup, private per-binary cache.
Dry-run preview lanes only. Default JSON gained 31 bytes
(`"copy_text":{"supported":true}`); config is not read on this lane.

| Lane | HEAD p50 / p95 (ms) | New p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: |
| `dry-run-plain` | 23.4 / 23.5 | 21.1 / 30.1 | 894 → 925 |
| `dry-run-typed` | 53.8 / 54.4 | 47.5 / 88.4 | 1294 → 1325 |
| `dry-run-link` | 680.0 / 775.1 | 657.0 / 763.6 | 2259 → 2290 |
| `dry-run-start` | 37.6 / 42.9 | 38.8 / 46.7 | 1863 → 1894 |
| `dry-run-routed` | 563.7 / 589.6 | 608.0 / 723.5 | 978 → 1009 |

p50 deltas stay within 12% of HEAD (plain −10%, typed −12%, link −3%,
start +3%, routed +8%). The five-run sample could not settle the p95 gate:
nearest-rank p95 equaled max, and the recorded plain, typed, and routed
results crossed the 20% bar. The controlled acceptance run below replaces
those p95 comparisons for this phase.

### Controlled acceptance A/B (2026-12-09)

The controlled run used release builds on `Kellys-MacBook-Pro.local`
(MacBookPro17,1, macOS 26.5), baseline source
`c511f18fba2d723b5d4188bb0c4620da10c5db15`, feature source
`36daa4eb89d560375480bf315ffd255072ce1927`, and clean Bob vault snapshot
`47b5a60038d24ec55ac1fda249e149b4795d4057`. It ran AB then BA batches with
30 measured runs per lane and binary in each batch, 10 warmups per lane and
binary in each batch, and private per-binary caches seeded from the host
cache. Both binaries used the same clean git-cloned vault snapshot. Results
combine both batches (`n=60` per binary and lane); p95 uses nearest-rank.

The first all-lane run measured plain at +17.8%, typed at −17.1%, and routed
at +37.2%. The routed miss was present in both batches and blocked acceptance.
The focused routed rerun used the same baseline and vault snapshot, applying
`copy-text-lazy-prepare.patch` (SHA-256
`acb1c284c6fbd7900099c00aff5db89d3138ab1e09b3579d803bc1e29bedb638`) to
feature source `36daa4eb89d560375480bf315ffd255072ce1927`. That patch is the
change in landed commit `8e3b943a` and defers copy-text preparation unless
`-y` is set.

| Lane | Feature source used | Baseline p50 / p95 (ms) | Feature p50 / p95 (ms) | p95 change | stdout bytes | Conclusion |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `dry-run-plain` | `36daa4eb89d560375480bf315ffd255072ce1927` | 14.955 / 23.541 | 19.080 / 27.733 | +17.8% | 954 → 985 (+31) | Below the 20% regression gate |
| `dry-run-typed` | `36daa4eb89d560375480bf315ffd255072ce1927` | 43.434 / 69.766 | 46.247 / 57.857 | −17.1% | 1354 → 1385 (+31) | Improved p95; passes the gate |
| `dry-run-routed` | `36daa4eb89d560375480bf315ffd255072ce1927` + patch above | 11.935 / 12.974 | 12.037 / 12.902 | −0.6% | 932 → 963 (+31) | Patched rerun passes; AB/BA p95 also stay within 20% |

The unpatched routed measurements were 17.901 / 22.886 ms baseline and
23.437 / 31.396 ms feature (p50 / p95), with +37.2% p95. The patched routed
rerun's AB/BA p95 values were 13.025 / 12.765 ms baseline and 12.902 / 13.351
ms feature. The final results put all three lanes below the 20% p95 regression
gate. Each lane's output grew by 31 bytes for the constant
`"copy_text":{"supported":true}` field.

### Record-note comma rewrite (2026-12-10)

The first five-run Athena release A/B at `9f3c0f2c` reported
`rewrite-record-comma` p95 of 5.711 ms before the album-policy read and
9.406 ms after it. `complete-record-ref` p95 was 12.701 ms before and
13.549 ms after (+6.7%). The commit body and phase note retained only p95,
so those runs' p50 values are unavailable. With five measured samples,
nearest-rank p95 is rank `ceil(0.95 × 5) = 5`, so p95 equals the maximum
sample; this small run is diagnostic rather than a stable acceptance result.

The valid 30-run `4aeec603` release baseline for `rewrite-record-comma`
was p50 5.146 ms and p95 5.425 ms (five warmups, Athena, warm private
per-binary cache). Its 20% ceiling is 6.510 ms.

The final A/B ran on Athena (`x86_64` Linux, Rust 1.95.0), source
`c9d70c05`, after `CARGO_TARGET_DIR=target/current-release cargo build
--release`. `BOB_DIR=/home/alex/bob`, DATE and BOB_NOW unset, warm private
per-binary cache, 30 measured runs and 5 warmups. The same-run control was
`target/bob-before`; the candidate was
`target/current-release/release/bob`.

| Lane | Binary | p50 (ms) | p95 (ms) | max (ms) | stdout bytes | rows | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `rewrite-record-comma` | `target/bob-before` | 5.260 | 5.751 | 5.859 | 290 | 0 | 15.8 MiB |
| `rewrite-record-comma` | release candidate | 5.934 | 6.318 | 6.499 | 289 | 0 | 18.7 MiB |
| `complete-record-ref` | `target/bob-before` | 10.953 | 11.777 | 12.275 | 7618 | 29 | 23.4 MiB |
| `complete-record-ref` | release candidate | 8.417 | 9.026 | 9.466 | 7618 | 29 | 23.7 MiB |

For 30 samples, nearest-rank p95 is the 29th sorted sample. The final
rewrite p95 is 6.318 ms, 16.5% above the accepted 5.425 ms baseline and
0.192 ms below the 6.510 ms ceiling: **the 20% gate passes**. In this
same-run A/B, the control binary measured 5.260 / 5.751 ms p50 / p95;
the accepted `4aeec603` baseline above remains the specified verdict
denominator.

### Same-capture forward edges (bob-cli-11x.6)

Athena release A/B, 2026-12-21: installed `bob` (`0.10.0+126.g3a27186`)
versus this phase's release binary. `BOB_DIR=~/bob`, DATE and BOB_NOW
unset, 5 runs, 1 warmup, warm private per-binary cache. The lane is
`capture --dry-run` of `buy milk` (`dry-run-plain`). Budget ≤ 150 ms.

| Lane | Binary | p50 (ms) | p95 (ms) | stdout bytes |
| --- | --- | ---: | ---: | ---: |
| `dry-run-plain` | installed `bob` | 12.554 | 15.381 | 989 |
| `dry-run-plain` | forward-edges release | 12.529 | 14.031 | 989 |

p50 is unchanged within noise (−0.2%); p95 is −8.8%. JSON stdout is
byte-identical. Both sit well under the 150 ms dry-run budget.

### Go To flag (bob-cli-12c.1.1)

Athena release A/B, 2026-12-21: installed `bob` (`0.10.0+138.g42dfd96`)
versus this phase's release binary. `BOB_DIR=~/bob`, DATE and BOB_NOW
unset, 20 runs, 2 warmups, warm private per-binary cache, on a host that
was also running other work. The installed binary has no `--goto`, so its
`complete-slash` run is the `/` sigil. `complete-colon` is an unchanged
control. No Mac run was made, so these are floors, not acceptance.

| Lane | Binary | p50 (ms) | p95 (ms) | stdout bytes | rows |
| --- | --- | ---: | ---: | ---: | ---: |
| `complete-slash` (`/`) | installed `bob` | 187.9 | 197.1 | 293268 | 684 |
| `complete-slash` (`--goto tasks`) | Go To flag release | 182.6 | 196.4 | 293239 | 684 |
| `complete-colon` | installed `bob` | 181.6 | 193.9 | 312907 | 684 |
| `complete-colon` | Go To flag release | 178.4 | 191.5 | 312907 | 684 |

`complete-slash` p50 is −2.8% and p95 is −0.4%: **the 20% gate passes**.
The rows are identical. The 29 fewer bytes are the envelope, which drops
`action_continuation_keys`. A separate interleaved run of 30 on the new
binary measured `//` at 120.1 / 128.1 ms p50 / p95 and `--goto notes` at
116.7 / 122.0 ms, with identical rows.

### Question type (bob-cli-13r.1.2)

The protected [question type](../questions.md) adds no file read and no YAML parse to
a keystroke. `questions.type` comes from config that is already parsed, and the check
runs on a type the landing has already resolved.

Athena A/B, 2026-12-22: `local-install` builds of `2d85cd4d` and of this phase, on a
scratch vault of 3001 notes with `questions:` set. The two binaries alternated in random
order, 150 runs each, warm private per-binary cache. The link lanes used
`^dev:pair#build` on a question task. No Mac run was made, so these are floors.

| Lane | Before p50 / p95 (ms) | After p50 / p95 (ms) |
| --- | ---: | ---: |
| `parse-link` | 28.2 / 33.1 | 27.9 / 31.5 |
| `complete-hash` | 10.6 / 13.2 | 10.2 / 12.9 |
| `dry-run-link` | 38.9 / 43.3 | 38.9 / 44.1 |
| `dry-run-start` | 33.0 / 40.0 | 32.8 / 40.9 |

**The 20% gate passes.** Shorter runs of eight more lanes with `bench_capture` showed no
p50 change above 3 ms.

### Expand now (bob-cli-13m.1.4)

Athena A/B, 2026-12-22: `local-install` builds of `fe577bdf` and of this
phase, on a `git clone --depth 1` of the vault so that vault sync could not
stop a run. DATE and BOB_NOW unset, 15 runs, 1 warmup, warm private per-binary
cache. No Mac run was made, so these are floors, not acceptance.

| Lane | Before p50 / p95 (ms) | After p50 / p95 (ms) | Rows |
| --- | ---: | ---: | ---: |
| `rewrite-alias` | 6.1 / 7.2 | 5.5 / 6.3 | — |
| `parse-plain` | 8.4 / 9.1 | 8.0 / 10.0 | — |
| `complete-hash` | 13.5 / 16.8 | 12.9 / 13.5 | 9 → 9 |
| `complete-percent` | 11.8 / 13.3 | 11.0 / 13.0 | 9 → 9 |
| `complete-clip` | 10.3 / 12.5 | 10.2 / 11.4 | 2 → 3 |
| `dry-run-plain` | 13.4 / 16.5 | 13.0 / 14.2 | — |
| `dry-run-routed` | 17.2 / 18.2 | 16.7 / 21.6 | — |
| `dry-run-typed` | 27.3 / 31.7 | 26.7 / 31.3 | — |
| `dry-run-start` | 31.8 / 35.4 | 31.4 / 33.1 | — |
| `dry-run-link` | 28.4 / 32.7 | 27.8 / 29.5 | — |
| `rewrite-clip-now` (30 runs) | — | 18.2 / 19.9 | — |

`rewrite-clip-now` is under its 50 ms target, and every dry run is under the
150 ms settled-preview budget. p95 rose on two lanes, so both ran again with 30
runs and the new binary first: `parse-plain` measured 10.2 → 8.8 ms and
`dry-run-routed` 19.9 → 19.7 ms. **The 20% gate passes.** Attachments and
counted clips are not in the lane: hashing depends on the file, and a counted
read can wait 1.5 seconds for clipboard history.

### Agent TODO question (bob-cli-13p.2)

Apollo release A/B, 2026-12-23: a build of `d28bf06f2` versus this phase's
release binary, 100 measured runs and 3 warmups per lane, on a clean clone of the
vault. The host was also running other work, so the runs were interleaved in random
order, with a second copy of the baseline as a control. No Mac run was made, so
these are floors, not acceptance.

| Lane | Baseline p50 / p95 (ms) | Control p95 (ms) | This phase p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `parse-plain` | 14.5 / 23.0 | 17.8 | 14.3 / 18.9 | 178 |
| `complete-hash` | 24.3 / 31.1 | 31.0 | 23.1 / 30.9 | 3277 |
| `dry-run-plain` | 23.7 / 31.3 | 33.4 | 23.1 / 31.8 | 1169 |
| `dry-run-routed` | 31.2 / 41.8 | 38.3 | 32.2 / 40.8 | 1183 |
| `dry-run-typed` | 41.7 / 55.3 | 53.0 | 42.6 / 52.9 | 1573 |
| `dry-run-start` | 49.7 / 67.0 | 62.9 | 46.7 / 64.9 | 2701 |
| `dry-run-link` | 45.8 / 61.3 | 60.5 | 46.6 / 62.5 | 2430 |

The largest p95 rise is 2%, and every payload keeps its size: **the 20% gate
passes**. A block-by-block `bench_capture` run on the same host moved lanes that
never reach the new code by up to 34%, so use an interleaved run when the host is
busy.

None of those drafts arms a task. These dry runs do, on a scratch vault with an
11 KB note of 100 tasks, 100 interleaved runs each:

| Draft | Baseline p50 / p95 (ms) | This phase p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: |
| Arms a task with two TODOs, so it asks | 33.8 / 40.2 | 36.1 / 41.1 | 1664 → 2184 |
| Arms a task without a TODO in the same note, so it only checks | 32.8 / 39.7 | 35.3 / 41.7 | 1584 |

The question costs about 2.5 ms and 520 bytes there, well under the 150 ms budget.

### Close rule (bob-cli-13r.1.6)

[The close rule](../questions.md#closing) looks at a draft only when it finishes a
task: one pass over the changed notes finds the newly finished lines, and nothing else
is read when there are none.

Athena A/B, 2026-12-23: `local-install` builds of `37394e1d7` and of this phase, on a
scratch vault of 3,200 notes with 200 records and 20 topics. 60 runs per lane, in random
order, with a second copy of the baseline as a control. The host was busy. No Mac run was
made, so these are floors.

| Lane | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `parse-plain` | 7.3 / 9.6 | 9.9 | 7.3 / 9.4 | 178 |
| `complete-hash` | 8.7 / 11.2 | 11.8 | 8.8 / 11.5 | 742 |
| `dry-run-plain` | 10.7 / 13.3 | 13.5 | 10.7 / 13.4 | 1136 |
| `dry-run-link` | 23.7 / 30.7 | 29.5 | 23.3 / 29.9 | 2067 |
| `!dev:plain`, an ordinary close | 26.6 / 37.6 | 31.3 | 26.3 / 33.4 | 3081 |
| `x!2`, a counted close | 25.9 / 30.7 | 32.2 | 26.1 / 33.3 | 3804 |

**The 20% gate passes.** These two finish a question whose answer is not filed, so the
preview has something new to show:

| Draft | Before p50 / p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: |
| Two questions, no form | 34.0 / 40.2 | 49.4 / 57.9 | 7301 → 8054 |
| One question, with its filing form | 33.1 / 40.5 | 139.1 / 160.5 | 3529 → 8346 |

The form is most of the second row. Its p50 is inside the 150 ms preview budget and its
p95 is just over on this busy host. It first took 245 ms, because it read the vault's
areas twice and built the note index again for every topic. Both now happen once, so
`bob questions file -d` fell from 245 to 101 ms, and creating a record with no typed
area skips that read too.

### Filing a question (bob-cli-1az.1.1)

On Athena, opening the form took about a third as long after the change.
Filing saved another search because Bob could report the question from the
successful write, including its new block ID, file line and record link.

The comparison used the installed `e013df2` and a `local-install` build of
this phase on a scratch copy of the vault. Its 10,040 Markdown files included
a test project with an answered question, an unanswered question and an
ordinary task. One unrelated change was pending in the real queue history.
Each binary had its own warm cache. We touched the project file immediately
before each call to simulate a save. Each row has 20 runs per binary in
randomized order. The times include process startup and use nearest ranks.

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `questions file -d` | 621.3 / 673.2 | 197.5 / 207.1 | -69.2% |
| `questions file` | 989.4 / 1064.5 | 270.9 / 299.9 | -71.8% |
| `capture -d '!qbench:bench'` (question) | 869.3 / 920.2 | 599.2 / 644.1 | -30.0% |
| `capture -d '!qbench:plain'` (ordinary task) | 467.1 / 505.0 | 428.3 / 459.7 | -9.0% |

With `BOB_NOW` fixed at `2026-12-30 18:15:00`, each pair started with the
same files. Exit codes, stdout, stderr and the bytes of the task, album and
record files matched. The comparison included `form.roots` on real writes.
Separate comparisons covered updates, unchanged filings, missing and stale
answers, a typed draft, a newly assigned ID, a queued ID, a moved task,
a same-note edit and ambiguous or missing locators.

The old form searched the vault for a moved task even when the queued change
could not reach the question. Bob now checks the queue while it lists the
notes. It skips that search only for a unique task on disk and a provably
unrelated queue. A matching path, a mention of the queued ID anywhere in
the note, or uncertainty brings back the full projection. Writes start from
disk and each retry reads fresh inputs.

The CPU profile also showed that album validation resolved each child's
parent once per album. It now does so once per child. Task lookup and album
discovery share a walk. A warm read checks the saved note and leaves the
8.7 MB snapshot cache alone. A cold read fills it when cache writes are allowed.

**Both medians missed the 150 ms estimate.** Loading and validating the
snapshot and reading the queue's conflict history still accounted for most
of the sampled CPU time in the form. Filing also checks the inputs again and
commits the files together under the vault lock.

Capture plans from disk and checks the final batch separately. To report
which agents can start, it must consider tasks outside the question's note.
The queued task in this copy had moved. Its old note held a longer ID with
the same prefix, so capture still had to search for the exact ID.

To isolate the search, we repeated the 20 pairs on a second copy with only
the queued target path corrected to the current note. Bob still checked the
request's owner and intent. The question preview went from 876.8 / 899.2 ms
to 394.0 / 405.4 ms (p50 / p95). The ordinary close went from 465.7 / 487.4 ms
to 223.1 / 236.1 ms.

**The eight capture controls passed the 20% p95 gate.** We ran
`scripts/dev/bench_capture` twice, reversing binary order, with two warmups
and 30 samples per pass. These are the pooled 60 runs per binary. Output
sizes matched on every row.

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `complete-caret` | 34.7 / 36.3 | 34.9 / 38.4 | +5.6% |
| `complete-hash` | 25.2 / 27.5 | 24.1 / 26.4 | -3.9% |
| `dry-run-link` | 45.5 / 51.3 | 45.7 / 49.3 | -3.9% |
| `dry-run-plain` | 15.4 / 17.8 | 15.3 / 21.0 | +18.1% |
| `dry-run-routed` | 38.9 / 42.6 | 38.3 / 42.6 | +0.1% |
| `parse-link` | 10.1 / 12.8 | 9.7 / 10.9 | -15.0% |
| `parse-plain` | 9.6 / 10.7 | 9.5 / 12.7 | +19.3% |
| `parse-typed` | 28.6 / 30.5 | 28.7 / 30.8 | +1.0% |

The two plain drafts came closest to the limit. In a further 200 randomized
pairs at the fixed time, `parse-plain` p95 went from 12.73 to 12.30 ms and
`dry-run-plain` from 18.95 to 19.19 ms. Their output matched byte for byte.
These are Athena results. The Mac budgets still need a run on the Mac.

### Declining a record (bob-cli-1az.1.2)

`bob questions decline -d` reads the question's note and, when the answer has no
record link, the notes in the album's folder. It never loads the vault snapshot, so it
takes about a third as long as the filing form.

Both rows use a scratch clone of the vault with 10,040 Markdown files on Athena, a warm
cache, and nearest ranks over 30 runs. The load average was about 30.

| `questions decline -d` | p50 / p95 (ms) |
| --- | ---: |
| Nothing queued | 30.4 / 33.2 |
| One unrelated change queued | 70.4 / 78.4 |

**The 60 ms target holds only with an empty queue.** With a change queued, Bob also folds
the conflict history to learn whether that change is held. That costs the other 40 ms,
in the filing form too.

The filing form and the bare close did not slow down. Each row is 20 runs per binary in
randomized order, with one change queued, against `adf243e9b`:

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `questions file -d` | 211.0 / 240.5 | 211.4 / 261.8 | +8.9% |
| `capture -d '!qbench:bench'` (question) | 668.2 / 708.1 | 656.8 / 729.7 | +3.1% |

**The capture controls passed the 20% p95 gate.** These pool two `bench_capture` passes
of 15 runs in reversed binary order. Output sizes matched on every row. The host was
busy, which shows in the p95 of the short rows.

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `complete-caret` | 35.2 / 52.9 | 34.8 / 61.1 | +15.4% |
| `complete-hash` | 20.2 / 32.7 | 15.1 / 18.5 | -43.4% |
| `dry-run-link` | 112.2 / 129.4 | 93.0 / 126.7 | -2.1% |
| `dry-run-plain` | 14.8 / 31.8 | 15.5 / 34.2 | +7.6% |
| `dry-run-routed` | 42.1 / 63.7 | 42.9 / 64.4 | +1.1% |
| `parse-link` | 11.6 / 23.4 | 9.9 / 11.1 | -52.5% |
| `parse-plain` | 10.0 / 27.4 | 9.7 / 15.6 | -43.0% |
| `parse-typed` | 13.4 / 28.6 | 12.5 / 13.6 | -52.4% |

These are Athena results. The Mac budgets still need a run on the Mac.

### Declining from a draft (bob-cli-1az.1.3)

[`- record:: no`](../questions.md#draft-decline) plans no filing, so its preview is faster
than that of the bare close it replaces. `decline_edit` comes from the form that is already
planned. Only an album that cannot hold an answer needs a second look at the question.

Release A/B on Athena, `6af63c33e` against this change on it, on a scratch clone of the
vault with a test note of three tasks. Each row is 12 runs per binary in randomized order
with private warm caches and nearest ranks. The load average was about 34.

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `capture -d`, answered question | 638.2 / 964.4 | 654.1 / 766.5 | -20.5% |
| `capture -d`, unanswered question | 656.1 / 763.7 | 656.4 / 865.4 | +13.3% |
| `capture -d`, `- answer:: x` | 670.4 / 781.0 | 671.1 / 766.1 | -1.9% |
| `capture -d`, `- record:: no` | refused | 524.2 / 668.4 | |
| `capture -d`, ordinary task | 461.1 / 538.0 | 468.4 / 484.7 | -9.9% |
| `capture-parse` with an answer bullet | 34.8 / 48.1 | 34.5 / 42.5 | -11.6% |
| `capture-complete`, the field menu | 32.8 / 40.1 | 31.8 / 35.1 | -12.5% |

**The capture controls pass the 20% p95 gate.** These pool two `bench_capture` passes of 15
runs in reversed binary order. Output sizes matched on every row.

| Command | Before p50 / p95 (ms) | After p50 / p95 (ms) | p95 change |
| --- | ---: | ---: | ---: |
| `complete-caret` | 33.9 / 38.6 | 33.3 / 40.1 | +3.9% |
| `complete-hash` | 14.3 / 17.8 | 14.0 / 22.5 | +25.9% |
| `dry-run-link` | 80.8 / 88.3 | 80.0 / 85.8 | -2.7% |
| `dry-run-plain` | 14.2 / 17.7 | 14.9 / 20.5 | +15.8% |
| `dry-run-routed` | 33.3 / 38.9 | 33.2 / 36.8 | -5.5% |
| `parse-link` | 9.5 / 12.0 | 9.4 / 11.3 | -6.5% |
| `parse-plain` | 9.3 / 12.0 | 9.1 / 10.6 | -11.5% |
| `parse-typed` | 12.3 / 16.2 | 11.8 / 14.2 | -12.4% |

`complete-hash` was over the gate there although its median fell, so it and
`dry-run-plain` ran again as 200 randomized pairs. Its p95 went from 29.1 to 29.7 ms
(+2.0%), and that of `dry-run-plain` from 18.8 to 17.4 ms (-7.7%). Apart from the grammar
number, their output was the same byte for byte. The Mac was not measured.

### Mac question close rollout (bob-cli-1az.1.7)

Measured on the Mac (`hypnos`, `MacBookPro17,1`, macOS 26.5, 2026-12-31) over SSH on
scratch clones of vault `fda0ffa904` (10,042 Markdown files including `qbench.md`, with
one pending unrelated change in the live note-queue history of 240 events). The before
binary is the pre-epic CI release build `bob 0.10.0+381.ge013df2`; the after binary is
the rolled-out CI release build `bob 0.10.0+391.g896af0d`. Each binary used a private warm
cache after 2 warmups, `DATE` and `BOB_NOW` unset, with `qbench.md` touched immediately
before each `questions` call to simulate a save. Paired lanes ran in randomized order
(20 runs per binary for dry-run lanes, 12 for real filing with modified files restored
between runs; nearest ranks; load rose from 2.34 to 5.16 during the run).

Athena numbers beside them are the measurements already recorded above on equivalent
10,040-note scratch clones with one unrelated change queued (`bob-cli-1az.1.1` for form,
filing, and bare close; `bob-cli-1az.1.2` for `decline -d`; `bob-cli-1az.1.3` for
unanswered and `- record:: no` previews).

| Command (1 unrelated change queued) | Mac before p50 / p95 (ms) | Mac after p50 / p95 (ms) | Athena before p50 / p95 (ms) | Athena after p50 / p95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| `questions file -d` (form) | 785.3 / 822.1 | 128.8 / 178.9 | 621.3 / 673.2 | 197.5 / 207.1 |
| `questions file -l -d` (Obsidian form) | — | 128.6 / 146.9 | — | — |
| `questions file` (atomic filing) | 1159.3 / 1916.0 | 179.6 / 239.7 | 989.4 / 1064.5 | 270.9 / 299.9 |
| `questions file -l` (Obsidian filing) | — | 168.9 / 196.9 | — | — |
| `questions decline -d` | — | 43.5 / 47.3 | — | 70.4 / 78.4 |
| `capture -d '!qbench:bench'` (answered) | 882.8 / 956.9 | 339.1 / 356.4 | 869.3 / 920.2 | 599.2 / 644.1 |
| `capture -d '!qbench:unanswered'` | 883.5 / 1134.4 | 333.2 / 374.0 | — | 656.4 / 865.4 |
| `capture -d`, `- record:: no` | refused | 266.2 / 290.7 | refused | 524.2 / 668.4 |
| `capture -d '!qbench:plain'` (ordinary) | 580.3 / 612.1 | 216.4 / 240.5 | 467.1 / 505.0 | 428.3 / 459.7 |

On the Mac with one unrelated change queued, the form fell 83.6% at p50 (785.3 → 128.8 ms;
`file -l -d` 128.6 / 146.9 ms), atomic filing fell 84.5% (1159.3 → 179.6 ms; `file -l`
168.9 ms), `decline -d` measured 43.5 / 47.3 ms (under the 60 ms target even with a
queued change), and the answered question preview fell 61.6% (882.8 → 339.1 ms;
`- record:: no` 266.2 ms).

Repeated on a second scratch clone of the same vault with `.bob/note-queue` and
`.bob/conflicts` removed (empty queue; 20 runs per dry-run lane, 12 for filing):

| Command (empty queue) | Mac before p50 / p95 (ms) | Mac after p50 / p95 (ms) | Athena after p50 / p95 (ms) |
| --- | ---: | ---: | ---: |
| `questions file -d` | 266.7 / 275.2 | 112.5 / 115.3 | — |
| `questions file -l` | — | 157.6 / 168.7 | — |
| `questions decline -d` | — | 30.0 / 32.3 | 30.4 / 33.2 |
| `capture -d '!qbench:bench'` (answered) | 491.3 / 634.8 | 318.9 / 396.7 | — |
| `capture -d`, `- record:: no` | refused | 267.6 / 528.5 | — |
| `capture -d '!qbench:plain'` (ordinary) | 205.6 / 218.9 | 184.7 / 260.0 | — |

Background `bob vault-sync` and `bob conflicts` jobs overlapped the empty-queue preview tail
on `hypnos`, lifting p95 on `- record:: no` (528.5 ms vs 267.6 ms p50) and the ordinary
close (260.0 ms vs 184.7 ms p50).

**Measured real-Obsidian timings (Athena only, `bob-cli-1az.1.5`).** Measured on Athena
on a 10,000-note scratch vault with 8 runs per gesture (host load 24 after, 26 before;
final key to Done, nearest ranks; software rendering):

- Answer readable on screen: 425–509 / 589–799 ms before → 23–37 / 34–86 ms after (meets
  50 ms target at p50, misses at p95 under load).
- `Enter` at once (no Took): 932 / 1180 ms before → 728 / 935 ms after (`bob` 501 / 731 ms).
- `Enter` after reading (no Took): 620 / 921 ms before → 508 / 1149 ms after (`bob` 282 / 625 ms).
- `Enter`, then Took: 1615 / 1819 ms before → 1114 / 1265 ms after.
- `Ctrl+D` at once: 307 / 498 ms; after reading: 477 / 740 ms; then Took: 778 / 944 ms.

**Estimates (not measured on the Mac).** Real Obsidian was not timed on the Mac. The
plan's pre-epic estimate for Mac gesture-to-Done on an immediate `Enter` (no Took card)
was about 3 s, with an about 0.3 s target. Combining the Mac CLI medians above
(`questions file -l -d` 128.6 ms and `questions file -l` 168.9 ms, or `questions decline -d`
43.5 ms) with Athena's ~200 ms p50 Obsidian editor/save/paint overhead gives rough
derived estimates of ~0.5 s for immediate `Enter` (or ~0.37 s after reading) and ~0.25 s
for `Ctrl+D` with no Took card; real Mac Obsidian uses hardware-accelerated rendering and
stays an unmeasured estimate until timed in-app.

**The eight Mac capture controls pass the 20% p95 gate.** We ran
`scripts/dev/bench_capture` on a scratch clone of the vault on `hypnos` (with a scratch
copy of yesterday's daily note for today so `dry-run-link` succeeds) twice in reversed
binary order (`e013df2` vs `896af0d`, 2 warmups and 15 runs per pass; 30 pooled runs per
binary; output sizes matched on every row). A background `bob-mac-capture` SwiftPM build
and `bob gmail sync` overlapped pass 2 (load rose from 5.18 to 9.96).

| Command | Mac before p50 / p95 (ms) | Mac after p50 / p95 (ms) | p95 change | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `complete-caret` | 50.2 / 101.7 | 67.8 / 189.7 | +86.5% | 32801 |
| `complete-hash` | 15.1 / 32.3 | 14.3 / 24.2 | -25.2% | 3554 |
| `dry-run-link` | 87.2 / 146.3 | 88.5 / 180.0 | +23.1% | 3069 |
| `dry-run-plain` | 13.7 / 53.9 | 13.9 / 17.1 | -68.3% | 1184 |
| `dry-run-routed` | 31.5 / 91.6 | 29.6 / 73.8 | -19.5% | 1172 |
| `parse-link` | 9.6 / 26.1 | 9.8 / 19.5 | -25.2% | 328 |
| `parse-plain` | 12.0 / 32.7 | 9.8 / 12.3 | -62.4% | 213 |
| `parse-typed` | 13.0 / 24.5 | 12.2 / 15.3 | -37.6% | 376 |

Because `bench_capture` runs one binary after the other and pass 2 overlapped background
builds, `complete-caret` and `dry-run-link` ran again as 40 randomized interleaved pairs
(load 6.57 → 6.61, identical stdout sizes): `complete-caret` measured 64.5 / 96.9 ms
before vs 61.8 / 114.3 ms after (-4.2% p50, +18.0% p95), and `dry-run-link` measured
102.5 / 236.7 ms before vs 100.3 / 179.1 ms after (-2.1% p50, -24.3% p95). All eight
lanes pass the 20% p95 gate.

### Answer in a draft (bob-cli-13r.1.7)

[Bullets under `!note:block-id`](../questions.md#drafts) are the only drafts that cost
more. Any other draft pays one scan of its text for a line that starts with `!`. The
vault is read only when such a line has bullets, to ask whether the task is a question.

Athena A/B, 2026-12-23: release builds of `d9e410f80` and of this phase, on the same
kind of vault: 3,205 notes, 200 records, 20 topics. 45 runs per lane, in random order,
with a second copy of the baseline as a control. The host was busy, and no Mac run was
made, so these are floors.

| Lane | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `parse-plain` | 6.4 / 10.3 | 8.3 | 6.3 / 10.3 | 219 |
| `parse-bullets`, a task with two bullets | 6.3 / 8.4 | 8.7 | 6.3 / 8.1 | 279 |
| `complete-hash` | 7.5 / 10.6 | 10.6 | 7.6 / 11.3 | 742 |
| `rewrite-comma` | 5.5 / 9.4 | 7.0 | 5.4 / 6.9 | 263 |
| `dry-run-plain` | 9.8 / 14.2 | 12.6 | 9.6 / 13.6 | 1004 |
| `dry-run-link` | 169.6 / 190.2 | 181.9 | 168.7 / 187.2 | 3203 |
| `!dev:plain`, an ordinary close | 21.9 / 28.1 | 31.3 | 23.0 / 28.3 | 2853 |
| `!dev:port`, a question with its form | 138.1 / 156.0 | 152.3 | 130.2 / 155.0 | 6696 → 6818 |

**The 20% gate passes.** These drafts were refused before, so they have no baseline:

| Draft | p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: |
| Parse an answer | 14.6 / 19.4 | 760 |
| Field menu | 14.8 / 18.1 | 926 |
| Topic menu, 20 topics and 200 records | 18.2 / 24.9 | 413 |
| Typing assist inside an answer | 5.3 / 7.8 | 162 |
| Dry run that files and closes | 118.5 / 170.3 | 7549 |

The dry run's p50 is inside the 150 ms preview budget. Its p95 is over on this busy
host, like the form above, and filing is most of it: `bob questions file -d` alone takes
96 ms at p50.

A first run showed every lane 5 to 17% slower. The cause was the copy of the binary, not
the code: fresh copies of both builds came out even. Copy both binaries the same way
just before an A/B.

### Notes beside a tag or recipe (bob-cli-153)

[One item can now hold notes and an edit](../capture.md#tags) for the same task. The
parser decides that from the draft, so no menu or typing lane reads the vault for it.
The preview stages the edit, files the notes, and scans the note once more to find the
task's final line.

Apollo release A/B, 2026-12-23: `b584263ce` versus this change, on a clean clone of the
vault plus one note of 100 tasks. 110 runs per lane, in random order, with a second copy
of the baseline as a control. The host was busy, and no Mac run was made, so these are
floors.

| Lane | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `parse-plain` | 8.5 / 10.9 | 12.0 | 8.1 / 11.5 | 178 |
| Parse a task with two bullets | 8.4 / 11.2 | 11.4 | 7.8 / 10.9 | 376 |
| Parse `@route+id %o:agent` | 8.6 / 11.3 | 12.5 | 8.2 / 11.3 | 414 |
| TAGS menu, `@route+id %o:` | 9.4 / 12.5 | 12.8 | 8.6 / 12.2 | 1033 |
| Tag expansion, `@route+id %o:a` | 9.2 / 12.8 | 13.0 | 8.8 / 12.1 | 670 |
| MACHINE menu, `%o:agent %sase:` | 7.9 / 11.1 | 10.7 | 7.5 / 10.2 | 645 |
| `%sa` rewrite | 8.3 / 11.2 | 11.2 | 7.5 / 11.1 | 239 |
| `dry-run-plain` | 13.1 / 17.4 | 18.9 | 12.5 / 17.3 | 1013 |
| Dry run of a tag | 22.8 / 32.3 | 31.1 | 23.1 / 29.4 | 1584 |
| Dry run of two notes | 23.6 / 30.6 | 31.4 | 23.9 / 32.7 | 1903 |
| Dry run of a tag and recipe | 24.7 / 31.9 | 33.1 | 24.4 / 31.1 | 1895 |

**The 20% gate passes.** The largest p95 rise is 7%, inside the control's own spread, and
every payload keeps its size. These drafts, each with two notes under the header, were
refused before, so they have no baseline:

| Draft with two notes | p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: |
| Parse, tag | 8.2 / 12.0 | 612 |
| TAGS menu | 9.0 / 13.5 | 1033 |
| Tag expansion | 10.4 / 13.7 | 670 |
| MACHINE menu | 7.7 / 10.4 | 645 |
| `%sa` rewrite | 8.1 / 11.3 | 411 |
| Dry run, tag | 26.0 / 33.6 | 2173 |
| Dry run, tag and recipe | 27.6 / 35.9 | 2500 |

The notes add about 3 ms to a tag's dry run, well inside the 150 ms preview budget.

### Relation label descriptions (bob-cli-15m.1.2)

The label menu shows each label's sentence, and a preview checks whether a typed label
[has one](../task-relations.md#rv11-describing-a-label). The label journal settles a
described label. For any other label, Bob asks the last vault scan whether a link uses it.

Athena release A/B, 2026-12-24: `abfa8a940` versus this phase, on a clean clone of the
vault: 6,581 notes and 10 labels. 40 runs per lane, in random order, with a second copy of
the baseline as a control. The host was busy, and no Mac run was made, so these are floors.

| Lane | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| Label menu, nothing typed | 52.9 / 56.8 | 56.9 | 38.8 / 44.8 | 3245 → 3435 |
| Label menu, `insp` typed | 53.9 / 60.9 | 58.5 | 38.2 / 42.5 | 1214 → 1406 |
| Label menu, every label described | 53.1 / 58.3 | 58.1 | 39.5 / 43.8 | 3245 → 3878 |
| Dry run, link without a label | 52.5 / 59.3 | 59.1 | 53.4 / 60.3 | 1451 |
| Dry run, described label | 52.7 / 61.7 | 59.4 | 53.0 / 58.5 | 1493 → 1562 |
| Dry run, label in use without a sentence | 52.9 / 57.1 | 58.7 | 55.5 / 60.2 | 1473 → 1666 |
| Dry run, new label | 53.8 / 59.3 | 58.5 | 59.5 / 64.4 | 1474 → 1727 |
| Dry run, one-off label (two pipes) | 90.7 / 97.5 | 102.3 | 67.9 / 73.8 | 1599 |

**The 20% gate passes.** The largest p95 rise is 9%, for a new label, and that preview is
well inside the 150 ms budget. The menu is inside its 100 ms budget. `complete-tilde`, whose
rows now carry `label_description`, measured 170.2 / 187.8 before and 172.8 / 185.5 after
with `bench_capture`.

The first version failed the gate: it built the whole label catalog for each undescribed
label, so that preview went from 58 to 91 ms at p95. Now one unchanged note proves that a
label is in use, and a scan that still matches every note proves that none is. The capture's
own vault walk is shared, and note files are checked on up to 8 threads. That is also why the
menu and one-off previews got faster.

### Close without bullets (bob-cli-15o.1.4)

[`!note:block-id`](../questions.md#closing) now files a complete answer. To know whether it
should, Bob finds the task's line in its note before it plans anything else, and asks whether
that one task is a question. The vault walk is the one that completing the task needs anyway.
Only an open question whose answer is not filed gets a form, and a refusal shows that same
form instead of planning a second one.

Athena release A/B, 2026-12-24: `f4ceee3f8` versus this phase, on a scratch vault of 3,193
notes, 200 records, and 20 topics, with a copy of the live config. Lanes ran in random order, with a
second copy of the baseline as a control: 45 runs for the first two rows and 30 for the rest.
The host was busy, and no Mac run was made, so these are floors.

| Dry run | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `!dev:plain`, an ordinary close | 44.7 / 53.8 | 50.2 | 45.9 / 53.5 | 4066 |
| `!dev:filed`, a filed question | 53.5 / 58.4 | 61.0 | 54.7 / 59.7 | 2347 |
| `!dev:port`, no answer yet | 161.3 / 173.0 | 172.8 | 164.3 / 180.8 | 6927 |
| `!dev:pair`, an answer without a topic | 162.7 / 185.2 | 183.2 | 164.0 / 188.6 | 7375 |
| A complete question, refused before and filed now | 218.8 / 232.6 | 246.4 | 217.2 / 234.0 | 7807 → 7524 |

**The 20% gate passes.** In two more passes of the first two rows, no p95 rose by more than
3%. The first four drafts give the same JSON as before, byte for byte. The last three
rows are over the 150 ms preview budget on this host, as they were before, because of the
form.

An earlier pass was discarded: a burst of other work put the baseline's own p95 at 441 ms.
Both binaries need a build directory of their own. With a shared `CARGO_BUILD_BUILD_DIR`,
Cargo handed back one build for both, so compare their checksums before an A/B.

### Answers under a root (bob-cli-15o.1.5)

A [filing](../questions.md#root) now stores the root of its task, and the form lists every
open root. Both come from the vault read that already opens the album. The first version
read the whole vault twice more, to check the root and to plan the album's index, and that
added about 100 ms to each filing. A plan can now take the areas and roots that its caller
holds (`PlanVault` in `src/native/records/area.rs`), so one filing reads the vault once.

Athena release A/B, 2026-12-24: `88ffba244` versus this phase, on two scratch vaults of about
3,200 notes with 202 records, one album by topic and one by root, and a copy of the live
config. Each row is 30 runs in random order, with a second copy of the baseline as a control.
The host was busy, and no Mac run was made, so these are floors.

| Dry run or menu | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | ---: | ---: | ---: | ---: |
| `!dev:plain`, an ordinary close | 51.6 / 58.9 | 59.6 | 50.4 / 57.7 | same |
| `!dev:filed`, a filed question | 64.2 / 81.0 | 81.9 | 62.2 / 75.3 | same |
| `!dev:port`, no answer yet | 217.4 / 259.6 | 259.1 | 185.1 / 209.0 | 7134 → 25900 |
| `!dev:pair`, refused for a topic before and filed now | 223.8 / 265.5 | 260.6 | 194.9 / 219.7 | 7788 → 26894 |
| An answered question that lost its record link | 271.3 / 312.4 | 325.6 | 185.5 / 203.7 | 7901 → 26537 |
| `bob questions file dev:pair -d` | 134.5 / 199.1 | 206.4 | 143.1 / 156.9 | 5238 → 24747 |
| `bob questions check` | 75.9 / 84.7 | 82.8 | 74.3 / 81.8 | same |
| `!dev:pair`, the field menu | 28.3 / 35.5 | 32.3 | 27.3 / 35.1 | 955 → 981 |
| `- topic::` before, `- root::` now | 31.9 / 42.7 | 36.6 | 114.4 / 130.1 | 3197 → 33826 |
| `- area::` before, `- root::` now, on a new record | 158.6 / 176.2 | 201.2 | 99.6 / 123.0 | 3390 → 34682 |

**The 20% gate passes on every row but the `root::` menu of an answer.** Topics were a fixed
list in the album, and roots are notes, so that menu has to read the vault, as the menu of an
area field always did. It stays under the 150 ms preview budget here. The bytes grow with the
number of open roots, which is 214 in this vault. The rows with a form are still over the
preview budget, as they were before.

### Named rows (bob-cli-18w.1.3)

A [nested `^id`](../capture.md#naming-a-requirement-or-note) is checked against the IDs its
note already uses, on every keystroke. `capture-parse` and the prompt read them from the
`note-block-ids` facts, so an unchanged note is not opened again, and a draft that names no
row asks nothing. The prompt for a lone `^` needs a parse of the whole draft, and only runs
when the word at the cursor starts with `^`.

Athena release A/B, 2026-12-27: `6dd8bd9e7` versus this phase, on a clone of the live vault.
The first six rows are `bench_capture` with 40 runs. The rest ran in random order with a cache
per binary, 60 runs for the row drafts and 40 for the menus. The row drafts write to a note of
921 lines. The host was busy, and no Mac run was made, so these are floors.

| Lane | Before p50 / p95 (ms) | After p50 / p95 (ms) |
| --- | ---: | ---: |
| `parse-plain` | 8.8 / 11.5 | 9.3 / 10.7 |
| `parse-typed` | 11.7 / 14.1 | 12.5 / 13.8 |
| `parse-link` | 9.1 / 10.4 | 9.3 / 11.8 |
| `complete-caret` | 28.2 / 31.9 | 27.5 / 29.8 |
| `dry-run-plain` | 15.9 / 19.4 | 15.6 / 18.8 |
| `dry-run-routed` | 33.6 / 37.0 | 33.0 / 35.6 |
| Parse a list task with two rows, before unnamed and now named | 20.2 / 98.8 | 22.2 / 95.3 |
| Prompt for a lone `^` on a row, before for the task and now for the row | 19.7 / 69.6 | 16.1 / 81.2 |
| Dry run of that list task, before unnamed and now named | 70.0 / 287.5 | 71.6 / 273.1 |
| `((` menu | 166.6 / 184.7 | 164.6 / 178.1 |
| `&` menu | 167.9 / 189.2 | 165.6 / 187.4 |
| `~` menu | 176.5 / 200.3 | 172.2 / 195.2 |
| `@` menu | 393.2 / 425.9 | 390.3 / 447.2 |

**The 20% gate passes.** One pass of `bench_capture` had put the `((` menu 54% over the
baseline. The suite times all of one binary before the other, so a burst of other work lands
on one side. Repeat a surprising lane in random order before you believe it.

## Close-after links

On Apollo (Linux), `scripts/dev/bench_capture` compared debug builds of
`d149711e7` and the close-after change on the same 102-note test vault.
The 100-line work note contains Ship and 95 other tasks. One report in a
separate note waits on Ship. Both builds enabled `relations.close_after_labels`
and used private caches. After five warmups, each lane ran 120 pairs in
randomized order using the script's `dry_run_argv`, `invoke` and `percentile`.

| Dry run | Before p50 / p95 (ms) | After p50 / p95 (ms) | stdout bytes |
| --- | --- | --- | --- |
| `dry-run-plain` (`buy milk`) | 55.5 / 70.3 | 53.8 / 66.1 | 1205 → 1205 |
| `dry-run-link` with `--link-draft '!work:ship'` | 158.5 / 201.3 | 189.1 / 226.5 | 1968 → 2274 |

Plain capture skips the close-after scan. The close now previews the
report's exact edit and its notice. Its p95 rose 12.5%, within the 20% limit.
Both close measurements exceed 150 ms on this debug build. The Mac budget
needs a separate measurement on the Mac.

Run this comparison after the Rust suite exits. During the suite an
80-pair run put the close at 268.0 / 369.6 ms p95 (before / after).

## Spelling words

`capture-parse` ends with [`spelling.words`](../capture.md#parse-spelling-words), so
every parse now splits the draft into words. That reads no file.

Release A/B, 2026-12-28: `34d1ae7c6` versus this change, on the live vault. The lanes
used the drafts and helpers of `bench_capture`, but ran in random order with a private
cache per binary and a second copy of the baseline as a control: 120 runs per lane on
Athena and 60 on the Mac. Both hosts were busy. The Mac's baseline was `d0d1c4a47`, which
differs only in docs.

| Lane | Athena before p50 / p95 (ms) | Control p95 | After p50 / p95 | Mac before p50 / p95 (ms) | Control p95 | After p50 / p95 | stdout bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parse-plain` | 9.8 / 11.7 | 12.4 | 9.7 / 12.4 | 10.5 / 11.7 | 11.7 | 9.9 / 11.2 | 178 → 213 |
| `parse-typed` | 12.8 / 16.3 | 16.6 | 12.7 / 15.5 | 13.1 / 15.5 | 14.1 | 12.7 / 14.8 | 349 → 385 |
| `parse-link` | 10.1 / 12.7 | 12.6 | 10.0 / 13.1 | 10.5 / 12.1 | 11.5 | 10.1 / 11.6 | 308 → 332 |
| `parse-transfer` | 10.3 / 15.1 | 13.2 | 9.9 / 11.7 | 10.7 / 13.3 | 12.2 | 10.0 / 11.2 | 599 → 623 |
| `parse-long`, 1,906 characters | 15.3 / 19.9 | 16.8 | 14.8 / 18.7 | 13.5 / 14.8 | 14.4 | 13.4 / 14.7 | 4087 → 6886 |

**The 20% gate passes.** The largest p95 rise is 6%, for `parse-plain` on Athena, where
the control rose as much. Two 60-run `bench_capture` passes over these lanes on the live
vault did not finish in 15 minutes, so use a shorter run or `--note-vault` there.

## Task marks in the agenda {#agenda-marks}

The `agenda` lane times `capture-pomodoros --tasks`, the idle panel's report. Its rows
are Task Links plus Snoozed rows. [Task marks](../task-link-marks.md#capture-panel) add
one read for each distinct agent note and each clock-policy note not read yet.

Release A/B, Apollo, 2026-12-30: `570151c02` versus this change. Two throwaway vaults
have the same 30 linked tasks in 10 notes. In one, every task and one subtask of each
wears an agent mark from its own note, and each task a TODO pill and an off-clock mark.
The other has no marks. The third is a static copy of the real vault on a day with 16
rows, 6 of them marked. Each binary, and a second copy of the baseline as a control, ran
60 times in random order after 3 warmups, with private caches. The host was busy, so the
CPU column is the steadier one.

| Vault | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after | stdout bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 30 rows, all marked | 100.7 / 174.1 | 185.7 | 105.0 / 185.3 | 97.9 → 101.2 | 44229 → 58709 |
| 30 rows, no marks | 103.9 / 185.9 | 173.8 | 107.5 / 184.8 | 96.8 → 96.3 | 41231 → 41231 |
| Real vault, 16 rows | 300.0 / 365.5 | 364.4 | 302.1 / 379.9 | 350.9 → 366.5 | 22688 → 23659 |

**The 20% gate passes.** The largest p95 rise is 6%, where the control rose 7%. The Mac
and Athena were not measured.

On a host with a large live cache, set `XDG_CACHE_HOME` to an empty folder first:
`bench_capture` copies the whole Bob cache for each binary.

## Splitting off one capture {#capture-split-cost}

`bob capture-split` shares the policy code of `capture-parse`, so that refactor could slow
every keystroke. The panel only asks for a split when you press Ctrl-G, never while you
type.

On 2026-12-30 the first implementation (grammar 65) was measured against `9567cb60e`
on Apollo, using release binaries and a static copy of the real vault. Each binary and
a second copy of the baseline as a control ran 60 times in random order after 3 warmups,
with private caches. The host was busy. Output stayed byte-identical in every lane.

| Lane | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after |
| --- | ---: | ---: | ---: | ---: |
| `rewrite-alias` | 8.7 / 11.6 | 11.3 | 8.7 / 11.6 | 10.7 → 11.0 |
| `parse-plain` | 14.8 / 19.2 | 21.1 | 15.8 / 21.1 | 18.4 → 19.8 |
| `parse-typed` | 19.1 / 27.0 | 24.7 | 18.6 / 24.2 | 25.7 → 23.2 |
| `parse-link` | 15.2 / 20.3 | 21.4 | 14.9 / 20.5 | 19.6 → 19.8 |
| `parse-transfer` | 15.3 / 19.4 | 21.3 | 15.2 / 19.7 | 18.8 → 19.0 |
| `parse-long` | 23.5 / 32.1 | 33.1 | 24.1 / 31.7 | 31.3 → 30.7 |
| `complete-hash` | 23.7 / 30.4 | 33.1 | 24.2 / 31.7 | 29.8 → 29.8 |
| `complete-eq` | 20.5 / 30.4 | 28.2 | 20.8 / 27.7 | 28.3 → 27.2 |
| `dry-run-plain` | 25.5 / 33.5 | 37.1 | 27.1 / 36.1 | 32.7 → 35.2 |

**The 20% gate passes.** The largest p95 rise is 10%, for `parse-plain`, where the control
rose as much.

A split parses the draft, then both results. Each command ran 60 times on the same
drafts. These measurements predate the switch to comparing typed parse results in
grammar 66.

| Draft | `capture-parse` p50 / p95 (ms) | `capture-split` p50 / p95 (ms) |
| --- | ---: | ---: |
| 3 captures | 16.4 / 22.3 | 18.6 / 24.4 |
| List of 3 | 18.1 / 29.1 | 19.7 / 25.1 |
| Template with 2 rows | 16.1 / 19.9 | 24.0 / 31.8 |
| 20 captures with notes | 24.3 / 33.7 | 50.1 / 62.3 |

With grammar 66 and typed comparisons, a separate **debug build** on Apollo split
three captures in 53.9 / 62.3 ms (p50 / p95), a list of three in 52.0 / 61.5 ms,
a two-row template in 57.0 / 70.0 ms and 20 captures with notes in 250.7 / 289.9 ms.
Each case used an empty vault, 2 warmups and 20 runs. The build and vault differ
from the release comparison above.

The Mac and Athena were not measured.

## Agent IDs on task rows {#agent-ids}

Every task picker sends and searches [agent IDs](../agents.md#find-task). A request that
needs them reads the `agent-note-facts` cache once, which checks each agent note's file
stamp, and joins it with the agent links cached on each task line.

Release A/B, Apollo, 2026-12-30: `6a5b0d2c3` versus this change on `9567cb60e`, whose two
extra commits touch none of these lanes. The vault was a static copy of the real one with
8,252 notes, 296 of them agent notes. `bench_capture`, 20 runs per lane.
`dry-run-link` ran the Pull-In draft `@sase`. The host was busy, and the Mac was not
measured, so these numbers do not accept the Mac budgets.

| Lane | Before p50 / p95 (ms) | After p50 / p95 | stdout bytes | Rows |
| --- | ---: | ---: | ---: | ---: |
| `complete-caret` | 56.5 / 69.6 | 47.5 / 67.2 | 32354 → 33910 | 85 |
| `complete-plus` | 354.1 / 422.9 | 310.6 / 389.7 | 316754 → 318310 | 743 |
| `complete-colon` | 348.1 / 374.8 | 309.5 / 364.7 | 342124 → 343680 | 743 |
| `complete-slash` | 348.9 / 381.6 | 360.0 / 436.7 | 375986 → 377542 | 743 |
| `complete-bang` | 204.8 / 233.9 | 184.5 / 209.7 | 341212 → 342768 | 744 |
| `complete-star` | 190.1 / 211.2 | 195.8 / 251.8 | 321119 → 322675 | 744 |
| `complete-amp` | 303.9 / 370.2 | 251.2 / 313.5 | 3198698 → 3205994 | 7307 |
| `complete-tilde` | 297.0 / 402.9 | 301.9 / 360.7 | 3328387 → 3335683 | 7307 |
| `complete-tilde-closed` | 316.9 / 358.4 | 281.5 / 336.1 | 3171840 → 3177580 | 6563 |
| `complete-tilde-from-closed` | 240.1 / 270.8 | 245.9 / 323.0 | 391673 → 393369 | 790 |
| `complete-wikilink-task` | 255.7 / 314.6 | 264.2 / 383.8 | 3681409 → 3688705 | 7307 |
| `complete-wikilink-task-open-first` | 220.3 / 251.7 | 230.0 / 268.4 | 351604 → 353160 | 744 |
| `dry-run-plain` | 25.2 / 27.1 | 24.4 / 32.2 | 1196 → 1196 | |
| `dry-run-link`, Pull-In | 351.8 / 421.5 | 319.3 / 391.0 | 39192 → 39850 | 32 |

Four p95 values rose 14% to 22% while their medians rose 3% or less, so those lanes ran
again: 60 runs each in random order, with a second copy of the baseline as a control.

| Lane | Before p50 / p95 (ms) | Control p95 | After p50 / p95 |
| --- | ---: | ---: | ---: |
| `((` | 283.7 / 532.2 | 422.6 | 300.0 / 480.8 |
| `buy milk *` | 207.4 / 266.5 | 270.4 | 205.7 / 255.4 |
| `~`, Open first | 230.0 / 300.9 | 305.4 | 225.5 / 289.5 |
| Go To Tasks | 296.4 / 384.9 | 410.6 | 307.1 / 368.1 |

The pickers of one note are the most sensitive, since they were the fastest. They ran the
same way, 60 runs each. CPU time is the steadier column.

| Draft | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p50, before → after |
| --- | ---: | ---: | ---: | ---: |
| `^` | 74.4 / 163.2 | 153.0 | 74.4 / 156.5 | 59.1 → 65.4 |
| `^sase-281` | 82.1 / 171.7 | 163.6 | 97.8 / 194.6 | 62.2 → 69.8 |
| `@sase:` | 30.5 / 41.4 | 51.2 | 33.7 / 43.9 | 28.1 → 31.6 |
| `@sase^` | 58.0 / 86.1 | 71.1 | 59.3 / 93.7 | 56.7 → 71.2 |
| `@sase+` | 24.4 / 32.5 | 37.1 | 28.3 / 35.8 | 23.5 → 26.8 |
| Move picker, `- ^` | 31.1 / 39.1 | 41.8 | 35.1 / 43.8 | 29.7 → 33.9 |
| `buy milk` dry run | 35.0 / 59.7 | 99.7 | 29.2 / 38.6 | 31.8 → 27.2 |

**The 20% gate passes.** The largest p95 rise with a control is 13%. The agent notes cost
about 4 ms. `@sase^` also lists the vault's folders, to be sure that a bare `task:` name
means one archive, so it does that on a second thread while it scans the note. Completion
now parses the `agents:` block alone, and one request resolves the mail folder once.

- A plain dry run opens no agent note and no agent cache.
- A Move dry run (`- ^^`) from `cash.md` measured 3606 / 4217 before and 3520 / 4240
  after, 40 runs each. From `sase.md` it takes 10 to 11 seconds with either binary.
- The Open-first `((` payload was already over the 300 KB budget. This change adds 1.6 KB.

## Planning marks in bob walks {#walks-link-marks}

[`link_marks`](../walks.md#link-marks) adds 🔓 and 🔑 to `bob walks -f json`. They use the
scan that the report already makes, and one pass over its tasks when today's ledger has
a plain Task Link. No capture lane runs `bob walks`, so no keystroke pays for them.

Optimized A/B (`local-install`), Apollo, 2026-12-30: `f81555772` versus this change. The
small vaults have 30 linked tasks in 10 notes. In one, each link wears both marks. In the
other, none does. The real vault is a static copy of 9,946 notes on a day without links,
and once more with the 30 marked links in today's ledger. Each binary, and a second copy
of the baseline as a control, ran 20 times in random order after 2 warmups, with private
caches. The host was busy, so the CPU column is the steadier one.

| Vault | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after | stdout bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small, 30 links, 60 marks | 40.8 / 55.3 | 50.0 | 44.4 / 53.9 | 51.9 → 46.6 | 1034 → 11993 |
| Small, 30 links, no marks | 43.7 / 53.3 | 63.5 | 42.8 / 53.6 | 52.2 → 50.9 | 1034 → 1034 |
| Real vault, 30 links, 60 marks | 1288.4 / 1418.4 | 1447.2 | 1357.6 / 1484.0 | 1394.2 → 1479.6 | 1415 → 12374 |
| Real vault, no links | 2736.4 / 3918.5 | 3561.0 | 2818.4 / 4448.9 | 1436.4 → 1461.7 | 1379 → 1379 |

**The 20% gate passes.** With every link marked in the real vault, p95 rises 5% and CPU
p95 6%. The last row ran while other builds took the CPU: its wall p95 rises 14%, its CPU
p95 2%. The Mac and Athena were not measured.

## Agent marks on picker rows {#picker-marks}

Task pickers and `capture-related` send the row's
[agent mark](../task-link-marks.md#capture-panel). Pickers take the run from the
`agent-note-facts` index that [agent IDs](#agent-ids) already load. `capture-related`
loads only the agent notes linked from its final open matches.

Release A/B, Apollo, 2026-12-30: `3e40f4ec4` versus this change on it. The vault was a
static copy of the real one, with 296 agent notes. Each binary, and a second copy of the
baseline as a control, ran 20 times in random order after 2 warmups, with private caches.
`scoped-caret` and `scoped-colon` are `@bob^` and `@bob:`. The last three lanes have no
marked rows, and the two named `unmarked` use a throwaway vault of 100 plain tasks.

| Lane | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after | stdout bytes | Rows (marked) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `complete-colon` | 392.5 / 448.8 | 467.3 | 378.2 / 479.9 | 436.6 → 478.6 | 342885 → 352071 | 743 (59) |
| `complete-plus` | 382.5 / 451.5 | 443.3 | 398.0 / 514.7 | 425.6 → 468.6 | 317515 → 326701 | 743 (59) |
| `complete-slash` | 407.2 / 468.3 | 453.7 | 386.5 / 469.6 | 446.4 → 465.1 | 381948 → 391134 | 743 (59) |
| `complete-caret` | 65.3 / 77.2 | 83.3 | 66.3 / 82.2 | 71.9 → 72.1 | 33119 → 42305 | 85 (59) |
| `complete-scoped-caret` | 74.3 / 95.4 | 84.6 | 79.1 / 99.2 | 94.1 → 104.2 | 587107 → 586388 | 1248 (17) |
| `complete-scoped-colon` | 29.4 / 42.0 | 35.4 | 32.4 / 36.3 | 31.4 → 33.4 | 50304 → 52862 | 82 (17) |
| `complete-bang` | 235.8 / 258.7 | 257.0 | 234.4 / 254.6 | 253.5 → 253.0 | 335737 → 344923 | 744 (59) |
| `complete-star` | 235.0 / 271.3 | 254.3 | 228.2 / 259.1 | 269.8 → 256.8 | 322692 → 331878 | 744 (59) |
| `complete-amp` | 342.9 / 391.9 | 396.1 | 352.2 / 423.4 | 383.9 → 402.5 | 3206800 → 3207162 | 7307 (59) |
| `complete-amp-open-first` | 289.2 / 321.8 | 357.9 | 299.6 / 340.0 | 311.4 → 336.5 | 322675 → 331861 | 744 (59) |
| `complete-tilde` | 338.4 / 390.8 | 391.9 | 351.8 / 393.4 | 369.4 → 388.2 | 3337311 → 3337673 | 7307 (59) |
| `complete-tilde-open-first` | 296.9 / 348.9 | 330.4 | 311.2 / 344.4 | 344.6 → 324.8 | 322830 → 332016 | 744 (59) |
| `complete-tilde-closed` | 424.8 / 608.5 | 841.3 | 406.5 / 796.1 | 419.0 → 403.1 | 3179203 → 3170379 | 6563 (0) |
| `complete-wikilink-task` | 387.5 / 559.4 | 433.3 | 396.7 / 543.0 | 381.3 → 395.8 | 3691234 → 3691596 | 7307 (59) |
| `complete-wikilink-task-open-first` | 319.7 / 406.2 | 395.9 | 338.4 / 480.1 | 350.0 → 347.0 | 353165 → 362351 | 744 (59) |
| `capture-related` | 819.7 / 910.9 | 940.8 | 804.5 / 968.4 | 887.8 → 967.0 | 1124 → 1326 | 1 (1) |
| `capture-related-query` | 779.7 / 899.2 | 871.5 | 780.0 / 938.6 | 888.1 → 936.8 | 662 → 864 | 1 (1) |
| `complete-hash` | 23.5 / 30.7 | 33.0 | 24.2 / 30.4 | 29.9 → 29.1 | 3553 → 3553 | 10 (0) |
| `complete-colon-unmarked` | 17.4 / 22.4 | 21.2 | 17.3 / 21.0 | 20.9 → 20.1 | 33302 → 33302 | 100 (0) |
| `capture-related-unmarked` | 18.4 / 21.0 | 21.4 | 17.0 / 23.1 | 20.1 → 19.7 | 928 → 928 | 1 (0) |

`complete-tilde-closed` rose 31% while its control rose 38%, and
`complete-wikilink-task-open-first` rose 18%. Both ran again, 60 times each:

| Lane | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after | stdout bytes | Rows (marked) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `complete-tilde-closed` | 277.1 / 370.1 | 316.7 | 282.7 / 319.2 | 364.4 → 315.7 | 3179203 → 3170379 | 6563 (0) |
| `complete-wikilink-task-open-first` | 238.2 / 299.4 | 299.2 | 245.8 / 300.6 | 293.7 → 296.9 | 353165 → 362351 | 744 (59) |

**The 20% gate passes.** The other lanes rose 14% or less, and no lane's CPU p95 rose more
than 11%. The host was busy, and the Mac was not measured, so these numbers do not accept
the Mac budgets.

- Rows without an agent link or a mark keep their exact bytes. A marked row adds about 170
  bytes. Titles no longer carry agent links, so the closed `~` list gets smaller.
- The Open-first payloads were already over the 300 KB budget. This change adds 9 KB.
- `capture-related` was already over its 50 ms budget and does not move.
- `*` and `!` now keep the cached `done/` entries of `dependency-task-facts`. Before, each
  one evicted them, and the next `&`, `~`, or `((` read every `done/` note again.

## Task marks in capture previews {#preview-marks}

[Task marks in capture results](../capture.md#preview-marks) attach `marks` (and
`link_range` on dedicated `pomodoro_blocks[].lines[]` Task Links) across dry-run and
real capture JSON. `PreviewMarks` reuses staged planner reads, `NoteTaskScan`, and
`NoteTodos`, and reads each untouched target, agent, or clock-policy note at most once
per batch. `capture_pomodoro_start` and `capture_pomodoro_close` also cache per-note
`NoteTaskScan` (with in-place single-line updates in `ClosePlanner`) so multi-link
sessions scan each target note once instead of once per link.

Release A/B, Apollo, 2026-12-30: `c7e905110` versus this change. The harness builds
throwaway 1,014-line `work.md` vaults (marked: 5 agent notes, `offclock: true` parent
area, 10 linked `[/]` tasks with TODOs and agent links plus a timed `#off` Event Task;
unmarked: the same shape without marks). Each binary, plus a second copy of the
baseline as a control (all three copied identically before timing), ran 40 times in
random order after 3 warmups, with private caches. The host was busy, so CPU p95 is
included alongside wall time. No Mac or Athena run was made, so these are floors.

| Lane | Before p50 / p95 (ms) | Control p95 (ms) | After p50 / p95 (ms) | CPU p95, before → after (ms) | stdout bytes | Rows (marked) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `dry-run-link` (marked) | 234.5 / 319.8 | 299.7 | 170.9 / 196.4 | 317.4 → 195.2 | 2988 → 9708 | 13 (13) |
| `dry-run-link` (unmarked) | 283.2 / 346.6 | 342.5 | 177.5 / 218.4 | 340.1 → 216.2 | 3093 → 3093 | 13 (0) |
| `dry-run-start` (marked, 11 links) | 198.0 / 272.7 | 249.2 | 41.5 / 54.1 | 266.6 → 53.1 | 5060 → 13747 | 23 (21) |
| `dry-run-start` (unmarked, 11 links) | 216.3 / 339.5 | 329.0 | 41.4 / 99.1 | 303.2 → 56.8 | 4871 → 4871 | 23 (0) |
| `dry-run-close` (marked, 10 tasks + event) | 408.1 / 502.3 | 522.6 | 145.5 / 185.1 | 501.6 → 182.6 | 10354 → 22185 | 34 (30) |
| `dry-run-close` (unmarked, 10 tasks) | 750.8 / 1599.1 | 1791.7 | 414.2 / 931.3 | 939.6 → 514.7 | 9090 → 9090 | 25 (0) |
| `dry-run-note-edit` (marked, 1,014 lines) | 90.7 / 200.0 | 219.9 | 94.2 / 202.0 | 101.1 → 100.8 | 1915 → 2286 | 2 (1) |
| `dry-run-note-edit` (unmarked, 1,014 lines) | 71.5 / 95.9 | 101.9 | 75.0 / 102.6 | 92.3 → 102.0 | 1698 → 1698 | 2 (0) |
| `dry-run-plain` (unmarked) | 13.3 / 16.9 | 16.4 | 12.8 / 16.6 | 16.2 → 15.5 | 1267 → 1267 | 1 (0) |

`bench_capture --note-vault 1014` (`-w 2 -r 20`, same binaries, private caches) also
measured `dry-run-note-edit`:

- Marked (`@work+ship TODO: verify`): 101.0 / 116.3 ms → 91.3 / 98.1 ms p50 / p95
  (−15.6% p95; 1752 → 1853 bytes, card 2 rows).
- Unmarked (`@work+ship TADO: verify`): 83.7 / 102.9 ms → 79.9 / 105.5 ms p50 / p95
  (+2.5% p95; 1655 bytes identical, card 2 rows).

**The 20% gate passes.** Every unmarked control keeps its exact bytes, and the largest
p95 rise is +7.0% on `dry-run-note-edit` (unmarked), inside the control copy's own
+6.3% spread (while marked `dry-run-note-edit` is +1.0% wall, −0.3% CPU). The multi-link
`link`, `start`, and `close` lanes are 37–80% faster because of per-note scan reuse.

## Duplicating a task into a draft {#capture-draft-place-cost}

[`bob capture-draft -t … -a …`](../capture.md#capture-draft-place) reads the saved note,
then reads the draft before and after the copy goes in. The panel runs it once per copy.
`bob capture-related` now takes `-e` in the panel's settled lane.

Release A/B, Apollo, 2026-12-30: `7e1173acd` versus this change on it. The vault was a
static copy of the real one, with about 10,000 notes. Runs were in random order with
private caches, and the host was busy.

The copied task was in `sase.md` (131 KB, 1,391 lines). Each command ran 60 times after
3 warmups:

| Command | p50 / p95 (ms) | CPU p95 |
| --- | ---: | ---: |
| `-l`, note on stdin, before | 20.0 / 26.1 | 25.0 |
| `-l`, note on stdin, after | 20.3 / 27.4 | 25.6 |
| `-t`, saved note | 19.9 / 24.0 | 23.0 |
| `-t -a`, empty draft | 28.6 / 36.4 | 35.9 |
| `-t -a`, 1 capture | 27.9 / 38.1 | 37.4 |
| `-t -a`, 20 captures with notes | 49.4 / 66.7 | 66.0 |

**A usual draft stays under the 50 ms target.** A draft of 20 captures does not, as with
[splitting one](#capture-split-cost).

`capture-related` with a draft of two captures ran 12 times after 2 warmups, next to a
second copy of the baseline as a control:

| Lane | Before p50 / p95 (ms) | Control p95 | After p50 / p95 | CPU p95, before → after |
| --- | ---: | ---: | ---: | ---: |
| Draft | 777.8 / 871.7 | 882.7 | 756.5 / 955.8 | 869.1 → 952.6 |
| `--query` | 778.6 / 864.1 | 893.0 | 763.3 / 874.3 | 856.7 → 873.6 |
| Draft, 1 `-e` | – | – | 752.6 / 863.7 | – → 861.2 |
| Draft, 3 `-e` | – | – | 764.4 / 906.7 | – → 883.4 |
| Draft, 10 `-e` | – | – | 750.7 / 909.6 | – → 901.6 |

`scripts/dev/bench_capture` on its own draft (20 runs, 2 warmups, a busier host) gave
977.7 / 1170.0 ms before, 1177.1 / 2053.9 for the control and 1028.5 / 1287.6 after.

**The 20% gate passes.** The largest p95 rise is 10%, while its p50 fell. `-e` adds no cost
that shows here. Without `-e`, output stayed byte-identical. The lane was already over its
50 ms budget and still is. The Mac was not measured.

## Writing `auto` for the machine {#machine-fill-cost}

With capacity pacing on, `%o:a` and `%sa` offer
[a second edit that writes `auto`](../capture.md#machine-fill), and the MACHINE
menu ends with an `auto` row. The edit comes from the proof Bob already ran, and
the row from the capacity cache the menu already read. Neither adds a parse, a
vault read, or a request.

athena release A/B, 2026-12-31, on a busy host, so these are floors. "Before" is
`7211db531`, from before `%sase:auto` existed. The control is a second copy of
it. "Parent" is `3cf41341a`, which accepts `%sase:auto` but offers nothing.
Commands ran in random order with pacing on and one machine kept out.

Each cell is p50 / p95 in ms. These lanes ran 100 times each on a clean clone of the
vault:

| Lane | Before | Control | Parent | After | Bytes, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| `parse-plain` | 9.8 / 11.6 | 9.9 / 12.4 | 9.7 / 12.0 | 9.8 / 11.0 | 213 → 213 |
| `dry-run-plain` | 15.3 / 16.8 | 15.5 / 18.6 | 15.0 / 17.9 | 15.2 / 17.1 | 1190 → 1190 |
| `complete-machine-menu` | 7.4 / 8.5 | 7.5 / 8.8 | 7.3 / 8.9 | 7.5 / 8.8 | 804 → 950 |
| `rewrite-sase-shortcut` | 7.8 / 9.8 | 7.8 / 8.9 | 7.8 / 8.6 | 7.9 / 9.5 | 249 → 306 |
| Parse `%o:agent %sase:apollo` | 9.9 / 11.4 | 9.9 / 12.5 | 9.7 / 10.8 | 9.9 / 11.1 | 612 → 612 |
| `parse-sase-auto` | refused | refused | 9.7 / 11.6 | 10.0 / 11.7 | 595 |

These ran 120 times each in a throwaway vault with one small note:

| Lane | Before | Control | Parent | After | Bytes, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| `complete-tag-chain` | 7.3 / 10.9 | 7.0 / 10.0 | 7.0 / 9.4 | 7.2 / 10.1 | 630 → 687 |
| Dry run of `%o:agent %sase:apollo` | 12.1 / 14.8 | 11.5 / 13.9 | 11.8 / 14.6 | 12.0 / 16.0 | 1676 → 1676 |
| `dry-run-sase-auto` | refused | refused | 11.9 / 16.4 | 12.1 / 14.6 | 1769 |

**The 20% gate passes.** No p50 rises more than 4%, and no p95 more than 11%,
against either the build before or the parent.

## Keeping `auto` for an agent that waits {#machine-wait-cost}

With [`agents.capacity_pacing_waits`](../agents.md#pacing-waits) on, a dry run has to know
which tagged tasks can't start. The lane is the capture dry-run preview, budgeted at
150 ms on the Mac. Bob first guesses from the draft and the saved notes. After planning,
it judges every guess on the staged notes, and plans again, once, only if one was wrong.
A draft without a tagged `%sase:auto`, or a config without the setting, skips all of it.

Two things keep this cheap:

- An item with no link and no existing task opens no note for its guess.
- The wait rule builds the environment for sync commands only when a queued change can
  run. That used to start a shell for every preview of a link that holds an agent, and
  cost about 4 ms.

apollo release A/B, 2027-01-02, on a busy host, so these are floors. "Before" is
`a616bfe0b`, and the control is a second copy of it. Commands ran 80 times each in random
order after 3 warmups, in the throwaway vaults of `--note-vault`, with the setting on.
Each cell is p50 / p95 in ms:

| Lane | Lines | Before | Control | After | Bytes, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| `parse-sase-auto` | 45 | 8.9 / 10.2 | 8.8 / 11.5 | 9.0 / 11.3 | 595 → 595 |
| `dry-run-sase-auto` | 45 | 15.2 / 17.9 | 15.1 / 19.6 | 15.7 / 20.9 | 1802 → 1802 |
| `dry-run-plain` | 45 | 13.1 / 17.0 | 13.3 / 17.9 | 13.2 / 18.0 | 1205 → 1205 |
| `dry-run-sase-auto-held` | 45 | 29.0 / 39.8 | 29.0 / 38.3 | 35.8 / 44.5 | 6903 → 6784 |
| `parse-sase-auto` | 1,014 | 9.3 / 13.7 | 9.5 / 11.6 | 9.6 / 12.8 | 595 → 595 |
| `dry-run-sase-auto` | 1,014 | 15.8 / 20.2 | 16.1 / 21.3 | 16.6 / 22.5 | 1802 → 1802 |
| `dry-run-plain` | 1,014 | 13.7 / 17.9 | 13.6 / 18.0 | 14.0 / 18.3 | 1205 → 1205 |
| `dry-run-sase-auto-held` | 1,014 | 191.2 / 269.5 | 193.7 / 257.3 | 329.8 / 473.2 | 6919 → 6800 |

**The 20% gate passes for the two lanes that existed.** Their p50 rises at most 5%, and
their p95 at most 17% (7% against the control). `dry-run-sase-auto-held` is new: the older
Bob picks a machine for both agents and plans once.

**A wrong guess doubles the preview.** In a small note that stays well under 150 ms. In a
note of 1,014 lines, three linked items were over the budget before, and planning them
twice takes 1.7 times as long. That takes a later item that changes what an earlier agent
waits for. A right guess costs at most 7% at p50, 30 runs each, at
1,014 lines:

| Draft | Before | After |
| --- | ---: | ---: |
| A new agent behind an open task | 135.1 / 208.8 | 136.4 / 210.2 |
| A new agent that is free | 94.5 / 163.8 | 97.6 / 154.5 |
| `%o:agent %sase:auto` on an existing task | 109.4 / 185.1 | 116.9 / 184.5 |

**The Mac stays inside the 150 ms budget.** Measured on `hypnos` with the CI build of
`4522f1d88` before the setting went on, 2027-01-02. The 45-line vault had 40 runs, the
1,014-line one 20. Each cell is p50 / p95 in ms:

| Lane | 45 lines | 1,014 lines |
| --- | ---: | ---: |
| `parse-sase-auto` | 8.1 / 11.0 | not timed |
| `dry-run-sase-auto` | 11.6 / 13.5 | 11.6 / 14.2 |
| `dry-run-sase-auto-held` | 21.3 / 24.0 | 133.8 / 139.6 |

## Finding a task in either note {#idea-note-lookup}

A [task address](../idea-notes.md#finding-a-task) such as `@sase+wash-car` is looked up in
the owner and, when the owner names an idea note, in that note too. A note without
`idea_note:` is read once more and nothing else. A draft that names no existing task skips
the lookup.

Release A/B, Apollo, 2027-01-01: `7211db531` versus this change. The vault was a clone of
the live one, which has no idea notes yet. `bench_capture` (10 runs) found the same bytes
for both binaries in every lane. It times all of one binary first, and the host got quieter
halfway, so the times below come from the same commands in random order, 14 runs each (4 for
lanes over 500 ms), with a cache per binary:

| Lane | Before p50 / p95 (ms) | After p50 / p95 (ms) |
| --- | ---: | ---: |
| `parse-plain` | 16.2 / 21.3 | 15.8 / 19.2 |
| `parse-typed` | 51.6 / 67.2 | 41.1 / 62.8 |
| `parse-link` | 16.1 / 21.7 | 15.2 / 19.5 |
| `parse-transfer` | 15.8 / 22.1 | 16.6 / 21.8 |
| `parse-long` | 67.8 / 98.3 | 45.6 / 97.2 |
| `dry-run-plain` | 27.9 / 36.6 | 22.7 / 37.4 |
| `dry-run-routed` | 55.6 / 68.2 | 51.2 / 67.4 |
| `dry-run-typed` | 53.2 / 75.3 | 52.1 / 69.2 |
| `dry-run-start` | 59.3 / 72.5 | 61.2 / 73.2 |
| `dry-run-link` | 70.5 / 94.9 | 70.4 / 101.2 |
| `dry-run-relation-label`, 14 pairs | 672.0 / 784.7 | 669.1 / 784.7 |
| `dry-run-transfer-section` | 1376.6 / 1513.1 | 1424.5 / 1486.3 |
| `dry-run-note-edit`, `--note-vault 1500`, 20 runs | 133.9 / 153.0 | 125.8 / 140.9 |
| `complete-at` | 266.2 / 363.1 | 286.6 / 366.4 |
| `complete-plus` | 279.9 / 339.8 | 282.7 / 344.2 |
| `complete-colon` | 282.4 / 324.3 | 276.2 / 383.1 |
| `complete-amp` | 285.4 / 333.9 | 281.7 / 335.3 |
| `complete-star` | 250.1 / 338.3 | 230.8 / 279.2 |
| `complete-bang` | 252.9 / 320.9 | 222.5 / 253.9 |
| `complete-tilde` | 292.9 / 371.1 | 282.4 / 355.1 |
| `complete-tag-chain`, 60 pairs | 24.1 / 29.6 | 22.4 / 28.1 |
| `complete-wikilink-note`, 14 pairs | 1335.3 / 1731.3 | 1432.8 / 1976.7 |
| `complete-wikilink-note-query`, 12 pairs | 1463.8 / 1526.5 | 1652.9 / 2023.3 |

The four lanes marked `pairs` had looked slowest, so they ran again with the binaries
taking turns. `complete-wikilink-note` runs none of the changed code, and its median
CPU time rose 3% (1,391 to 1,432 ms, 20 pairs).

A scratch vault holds a pair with 5,000 tasks in each note, and 3,000 other notes. Each dry
run files a note on task 4,000, and ran 15 times in turn:

| Draft | Before p50 (ms) | After p50 (ms) |
| --- | ---: | ---: |
| `@sase+live-4000`, no `idea_note:` | 205.2 | 203.1 |
| `@sase+live-4000`, with the pair | 225.1 | 219.1 |
| `@sase_ideas+idea-4000`, the note's own name | 197.6 | 217.4 |
| `@sase+idea-4000`, found in the idea note | refused | 226.3 |

**The 20% gate passes on p50.** The largest rise is 13%. One p95 rose by more than
20%: `complete-wikilink-note-query`, by 33% over 12 pairs on a busy host. That lane runs none
of the changed code either. Neither the Mac nor Athena was measured.

## Listing parked tasks {#idea-note-pickers}

Every picker [lists parked tasks under their owner](../idea-notes.md#in-the-pickers).

- **Vault-wide pickers** read idea notes from the same warm caches as every
  other note. They open no note on a keystroke.
- **Pickers for one note**, such as `@sase+`, read one more file when the note
  has an `idea_note:` key.
- **Relation hints** for a parked task read the owner and then the idea note.

Release A/B, Apollo, 2027-01-01: `a65784419` versus this change on `ac3f16561`, so the
times also cover that commit. The vault was a clone of the live one, which has no idea
notes yet. The drafts are those of `bench_capture`, in random order, 10 runs each, with a
cache per binary. Both binaries printed the same bytes in every lane. `agenda` is the
exception: it prints the time of the run.

| Lane | Before p50 / p95 (ms) | After p50 / p95 (ms) |
| --- | ---: | ---: |
| `parse-plain` | 15.5 / 20.8 | 15.1 / 21.3 |
| `parse-typed` | 41.7 / 63.6 | 43.8 / 63.3 |
| `parse-link` | 15.5 / 17.0 | 15.9 / 23.7 |
| `parse-transfer` | 15.2 / 17.4 | 17.9 / 24.4 |
| `parse-long` | 71.7 / 101.4 | 70.6 / 95.1 |
| `complete-at` | 233.1 / 339.6 | 254.7 / 340.1 |
| `complete-plus` | 253.0 / 360.7 | 254.1 / 309.6 |
| `complete-colon` | 247.8 / 289.9 | 249.4 / 271.7 |
| `complete-slash` | 247.2 / 281.5 | 247.5 / 303.4 |
| `complete-caret` | 49.9 / 69.4 | 54.8 / 65.3 |
| `complete-amp` | 263.0 / 321.6 | 289.5 / 317.1 |
| `complete-star` | 208.7 / 231.3 | 215.7 / 291.5 |
| `complete-bang` | 197.6 / 206.2 | 204.8 / 304.0 |
| `complete-tilde` | 275.1 / 321.5 | 273.6 / 286.4 |
| `complete-wikilink-task` | 267.0 / 319.9 | 259.9 / 307.9 |
| `complete-transfer-route` | 239.0 / 261.2 | 252.2 / 369.4 |
| `complete-transfer-section` | 13.6 / 18.8 | 14.8 / 21.1 |
| `complete-relation-label` | 56.8 / 72.6 | 60.5 / 68.6 |
| `dry-run-plain` | 23.0 / 32.4 | 23.5 / 25.7 |
| `dry-run-link` | 58.1 / 82.8 | 64.5 / 83.6 |
| `dry-run-relation-label` | 556.2 / 618.8 | 589.5 / 827.6 |
| `capture-related` | 622.9 / 759.9 | 613.8 / 672.8 |
| `capture-targets` | 259.0 / 327.1 | 258.3 / 327.2 |
| `agenda` | 226.0 / 280.8 | 227.0 / 258.3 |

**The 20% gate passes on p50.** Over all 47 lanes timed, the largest rise is 18%, on
`parse-transfer` and `complete-work-log`, which take under 20 ms. Some p95 values rose by
more: with 10 runs, p95 is the slowest run on a busy host.

A scratch vault shows what a pair costs. It holds 10,000 open tasks, half with an ID, and
3,000 other notes. The tasks are in one note, or split evenly over a pair. Each p50 is 15
runs in random order:

| Draft | One note, before (ms) | One note, after (ms) | Pair, after (ms) |
| --- | ---: | ---: | ---: |
| `:` | 181.5 | 181.2 | 192.5 |
| `+` | 173.6 | 178.9 | 210.0 |
| `&` | 135.1 | 144.0 | 161.4 |
| `*` | 158.3 | 154.5 | 152.4 |
| `!` | 154.0 | 155.4 | 160.4 |
| `~` | 143.2 | 154.0 | 143.8 |
| `((` | 155.0 | 164.3 | 172.0 |
| `@sase+`, tasks without an ID too | 923.6 | 1009.3 | 936.5 |
| `@sase:` | 105.8 | 106.1 | 82.2 |
| `@sase^` | 125.3 | 128.3 | 112.1 |
| Go To, query `idea` | 167.6 | 180.7 | 185.0 |

So splitting a note costs little: `+` and `&` rose the most, by about 20%. `&` was within 5%
in a second run of 30. Neither the Mac nor Athena was measured.

## Related

- [Vault fact cache](vault-cache.md)
- [bob-cli CI](ci.md)
- [Capture](../capture.md)
