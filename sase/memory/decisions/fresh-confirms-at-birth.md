---
keyword: Fresh Confirms At Birth
aliases:
  - fresh at birth
  - percent-f fresh
  - fresh next ready
summary:
  "Capture `%f` stamps a new task fresh Next and `%f0` stamps it fresh Ready
  P0 at birth; both refuse other return answers, and derived Blocked wins with
  the stamp kept."
metadata:
  status: accepted
  decided: 2026-11-30
---

**Applies to.** bob-cli capture and freshness review.

**Claim.** `%f` creates a task that is already reviewed: fresh Next (`[*]` plus `[fresh:: today]`, no Today link, no block ID), quiet today and due in NEXT after `freshness.next_interval`. `%f0` creates fresh Ready P0 (`[ ]` plus `[fresh:: today]`, no priority field), fresh Ready until its interval (destination `task_refresh`, else `freshness.interval`). Both are applied via `freshness::placement::stamp_fresh` as the last line transformation, add additive `fresh` / `fresh_lane` JSON and dim `· fresh Next` / `· fresh Ready` human suffixes, and refuse with `%s`, `%p`, or `%z` on the same line (one "when does this return" answer per line). A derived schedule or prerequisite still yields `[?]` Blocked with the stamp kept (TICKLER on recovery). A `%f0` birth stamp counts toward `upkeep_today` like any Ready stamp; `%f` births Next and never counts, like any Next row.

**Why.** Plain capture must stay unstamped so NEW keeps its safety net (`decisions:ready-is-freshness-gated`, whose spirit survives because default capture still lands in NEW), while a per-item gesture lets Bryan confirm at capture with a one-day leash. Confirming at birth skips today's walk without a second rule in two engines (Rust and bob-ledger-tools both count `fresh == today` outside `_templates` / `_conflicts`, excluding `/` and `*`).

Rejected alternatives: allowing `%f` with `%s` / `%p` / `%z` (reversible v1 cut; adding it later is non-breaking), or excluding birth stamps from upkeep (needs a second rule in two engines).

**Evidence.** `research:202611/capture_percent_how_family/capture_percent_how_family.md`; `plan:202611/capture_percent_task_directives.md` §1 and §4; bob-cli `4904aca6` (`feat(capture)`, grammar 36) plus `6ddb94c9` (completion menus). See [[decisions:ready-is-freshness-gated]].

**Cost.** `GRAMMAR_REVISION` 36 (additive; `%f` was `unknown_directive` before), plus the `%f` / `%f0` refusal matrix on every parse surface.

**Reopens when.** Bryan allows `%f` with another return answer, changes fresh lanes or upkeep counting, or makes capture fresh by default.
