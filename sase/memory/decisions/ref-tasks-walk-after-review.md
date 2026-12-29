---
keyword: Ref Tasks Walk After Review
summary: >-
  Due reading tasks (`#ref` or exact `^ref`) walk in REF, after REVIEW and before
  PENDING, stale ones included; the group only regroups, answers follow the row's base
  group, and a Done answer passes over likely closing reports once.
aliases:
  - REF group
  - ref tier
  - twelve-group walk
metadata:
  status: superseded-in-part
  decided: 2026-12-28
  superseded_by: decisions:question-reports-close-with-their-question
---

**Applies to.** `bob-cli` `bob freshness` (schema 19 and later) and `bob walks`; the
`bob-ledger-tools` review queue and footer (freshness namespace v17 and later); the
`bob-navigation-hotkeys` review keys; Bob Mac Capture's idle-agenda `s` mark.

**Claim.**

1. **The walk has twelve groups:** PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING
   → NEXT → RECURRING → TICKLER → ROTTEN → POST. REF is a commitment group
   (`stale_refs = ref`).
2. **REF regroups; it never adds.** Groups are worked out by the older rules first, GMAIL
   and REVIEW included. A row still in NEW, PENDING, NEXT, TICKLER, or ROTTEN moves to
   REF when it is a reading task: its own line carries the whole tag `#ref` (any case,
   outside inline code) or its block ID is exactly `^ref`. PRE, POST, PROJECTS (including
   a book's `^prj`), and RECURRING rows never move; neither do book chapters that lack
   `#ref` ([[decisions:books-are-read-chapter-by-chapter]]). GMAIL wins over REVIEW, and
   REVIEW wins over REF; a missing or unreadable agent note leaves a due reading task in
   REF when it has no newer reply. Stale reading tasks from ROTTEN walk in REF and count
   in commitments. What is due, and the total, do not change.
3. **Order and answers follow the base group.** `base_tier` keeps the old group, so keep
   counting, decay, lane release, and the Alt+P chip act as they do on that group. Inside
   REF, rows sort by `base_tier` in walk order and then by that group's own comparator,
   grouped by note afterward across base groups.
4. **Done passes over likely closing reports once.** When an advancing Done answer in
   Obsidian would land in REF, Navigation Hotkeys asks Ledger Tools
   (`closeAfter.closing`) for open tasks whose single direct `closed after` link points
   at the finished task (from memory only) and passes over uniquely matched REF rows once
   when another non-checklist landing exists. Passed rows stay counted, unjournaled, and
   reachable by `[s` or wrap; Bob alone decides what actually closes
   ([[decisions:closed-after-links-close-the-waiting-task]]).
5. **The machine name is `ref`; the label is REF.** There is no config switch; with no
   due reading task, the group does not appear. It shares PRE's and POST's cyan and wears
   the `#ref` open book in the Obsidian footer.

**Why.** Reading tasks were scattered over NEW, PENDING, NEXT, TICKLER, and ROTTEN, often
arriving in NEW before the work they reported on in REVIEW. Walking them in REF right
after REVIEW lets linked work reports close with their work before Bryan reaches them
([[decisions:closed-after-links-close-the-waiting-task]]), while reports for a
[[glossary:question-task]] keep plain links and stay for review. Including stale reading
tasks (`stale_refs = ref`) keeps all reading in one place, matching how
[[decisions:gmail-tasks-walk-in-their-own-group]] handles stale email tasks. Schema 13
retired the old REFERENCES group because it had its own `reference_interval` and opted
reading tasks out of ordinary lane freshness and keep counting
([[decisions:recurring-occurrences-walk-when-due]]). REF preserves ordinary freshness,
lane intervals, and keep/decay rules, copying the regroup-only pattern of
[[decisions:gmail-tasks-walk-in-their-own-group]] and
[[decisions:review-walks-in-its-own-group]]. Rejected alternatives:

- **A group with its own interval.** That would recreate the retired REFERENCES cadence
  and break unified lane freshness and keep counting.
- **Hiding reports until their work is done.** Reports still need review when their work
  is cancelled, held, or answered after close, and REF never hides due tasks.
- **Matching `^ref-…` block IDs.** Existing helpers accept `^ref-…` prefixes, which also
  match ordinary non-reading tasks in the vault; exact `^ref` preserves legacy reading
  tasks without sweeping in unrelated work.

**Cost.** Two engines must agree on the reading test (including inline-code masking) and
pass-over hints. Like GMAIL and REVIEW, lane rows answered in REF fall outside the
PENDING and NEXT `keep_rate` metric. Stale reading tasks count as commitments before the
"Commitments done" boundary.

Evidence: approved plan `plan:202612/ref_review_group.md` (epic `bob-cli-19i.1`,
`stale_refs = ref`); bob-cli `2249c1480` and `512bc9be9`; bob-plugins `229b939a` and
`c14997c0`; bob-mac-capture `1035dfcb`; vectors RF1–RF14 in `docs/freshness.md`, backed
by `tests/fixtures/freshness_ref/vectors.json`.

**Reopens when.** Stale reading tasks feel like upkeep that should stay in ROTTEN
(`stale_refs = rotten`), REF rows need answers or a cadence of their own, or pass-over
misses cause repeated cursor collisions.

Partly supersedes [[decisions:review-walks-in-its-own-group]] (the list of eleven groups
and the PENDING fallback for reading tasks with unreadable agents) and
[[decisions:recurring-occurrences-walk-when-due]] (the sentence that reading tasks use
ordinary groups).

Only the remark that reports for a question task keep plain links is retired; see
[[decisions:question-reports-close-with-their-question]].
