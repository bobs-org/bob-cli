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
ssh mac 'BOB_DIR=$HOME/bob python3 - --json -b $HOME/.cargo/bin/bob' \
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

Vault-specific ids (route, block id, type, pomodoro name, Go To sigil) come
from `capture-complete` before timing, so the same suite runs on any vault.
`complete-slash` uses `/` or `\` depending on which still opens `task_goto`.
`complete-star` uses `buy milk *` because a bare `*` is not completable.
`parse-after-commit` deletes only the private copy of the drawer and relation
caches, then runs `capture-parse`.

## Provisional Mac budgets

Acceptance is Mac p95, warm, real vault, release bob. athena numbers are
floors, never acceptance. The Today column for bob subprocess lanes is the
2026-12-02 Mac baseline from this phase. In-app paint spans
(`panel-order`, keystroke-to-paint) stay on the research signpost figures
until the mac-signposts phase records them.

| Interaction (Mac, warm, real vault, p95) | Today | Budget |
| --- | ---: | ---: |
| Hotkey → panel painted (`panel-order`) | 186–303 ms (signposts) | ≤ 60 ms |
| Type or name menu keystroke → rows painted | bob `complete-hash` 48 ms, `complete-eq` 49 ms | ≤ 50 ms |
| Picker first open → rows painted (vault-scale sigils) | 288–1618 ms bob (`@` 288, `:` 320, `\` 330, `+` 347, `((` 609, `*` 804, `~` 810, `&` 1618) | ≤ 100 ms (goal ≤ 16 ms from a warm snapshot) |
| Picker filter keystroke (local) | ~1 frame | ≤ 16 ms (unchanged) |
| Last edit → preview settled (ordinary, new task, link) | dry-run plain 25 ms, typed 63 ms, link 140 ms, start 262 ms, routed `@bob new task` 1729 ms | ≤ 150 ms |
| First parse after a commit | 3702 ms | ≤ 25 ms |
| `capture-related` (settled) | 370 ms | ≤ 50 ms (existing gate) |
| Default completion payload | 2.82 MB (`((`, 5709 rows) | < 300 KB (with opt-in open-first) |
| Processes per keystroke per lane | up to 2, plus kills (app) | ≤ 1, latest-wins |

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
| N vs 4N work counters < ~6× | mentions (`scan_mentions_counted`), `dependency_graph_counted`, link mirror (`scan_mention_sources_counted`) | Added by the mentions phase |
| Zero drawer-catalog loads on plain drafts | parse-plain | Added by the caches phase |
| First parse after commit rereads only written files | parse-after-commit | Added by the caches phase |
| Unchanged drawer, relation-label, and theme TTL sweeps do not write caches | cache sweeps | Added by the caches phase |
| Split completion loads its theme catalog at most once per call | split candidates | Added by the caches phase |
| Drawer completion and catalog rows stay byte-identical across cold, warm, and bypass runs | drawer pickers | Added by the caches phase |
| One dry-run shares one settings read, one theme catalog, one note catalog walk, one resolver index | dry-run plain/typed/link/start | Added by the preview phase |
| Plain new-task preview opens no more files than before (no snapshot reads, no catalog walk) | dry-run-plain | Added by the preview phase |
| Zero record, notebook, or `done/` body opens on the `+`/`:`/`/` lanes | complete-plus/colon/slash | Added by the link-lanes phase |
| Warm `+`/`:`/`/` opens zero note bodies (`LINK_TASK_FALLBACK_READS`) | complete-plus/colon/slash | Added by the link-lanes phase |
| Warm `[[` opens zero unchanged note bodies (`WIKILINK_FACT_PARSE_PATHS`) | complete-wikilink-note | Added by the link-lanes phase |
| Warm/cold/bypass byte-identity for `+`, `:`, `/`, `@`, `[[` | link lanes | Added by the link-lanes phase |
| Editor/parse updates do not parent-broadcast when shell state is unchanged | apply-parse-ui | `testHighlightPublishesEditorWithoutParentBroadcast`, `testUnchangedParseDoesNotPublishParent` |
| `plainDraft` cache is exact at text-change boundaries and is not reconstructed on highlight or selection | editor | `testRepeatedPlainDraftReadsDoNotReconstruct`, `testSetPlainDraftCachesExactTextWithoutReconstruction`, `testDirectAttributedAssignmentCachesText`, `testHighlightAndSelectionPreservePlainDraftCache`, `testUnicodeAndProgrammaticRewriteKeepExactCache`, `testNativeStyleAttributedWriteThenActionReadsCachedDraft` |
| Preview output and held-state changes stay in the preview owner; the panel publishes only when preview visibility changes | preview | `testPreviewUpdatesStayInPreviewOwnerExceptForShellVisibility`; stale held outputs still fail current-draft and analysis-generation guards |
| Completion selection, picker filter, and presentation refreshes stay in the completion owner; the panel publishes only deduplicated visibility and layout inputs | picker-index | `testCompletionSelectionAndPickerFilterStayInCompletionOwner` |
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

## Related

- [Vault fact cache](vault-cache.md)
- [bob-cli CI](ci.md)
- [Capture](../capture.md)
