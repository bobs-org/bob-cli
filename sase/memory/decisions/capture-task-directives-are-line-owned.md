---
keyword: Capture Task Directives Are Line-Owned
aliases:
  - line-owned task directives
  - percent task directives
summary:
  "Schedule, snooze, and priority are line-owned `%s` / `%z` / `%p` task
  directives at either line edge; trailing `s:` / `z:` / `$` (and `p:`) refuse
  with teaching rewrites, and out-of-range `$` stays prose."
metadata:
  status: accepted
  decided: 2026-11-30
---

**Applies to.** bob-cli capture and Bob Mac Capture (thin client; no Swift grammar work).

**Claim.** `%s<N>`, `%z<when>`, and `%p<N>` configure the task their own physical line writes. They sit at either edge of that line under the same edge rule `%c` uses: only other markers may stand between the token and the line edge. The old trailing-only `s:<N>`, `z:<when>`, bare `z:`, bare `$`, `$<N>` within the configured levels, and `p:<N>` are retired teaching errors, recognized only in their formerly valid trailing position, each with a `retired_*_marker` code and a `DiagnosticRewrite` to the `%` spelling. `$` above the configured range (for example `Pay Bob $50`), `$0`, and decimals such as `$19.99` become plain prose; a leading `s:3` or mid-line `z:` stays prose, and bare `s:` never becomes valid.

**Why.** One `%` sigil answers every "how" question, as `decisions:capture-sigils-say-where-what-how` intends. Two dialects (`%c`/`%n`/`%t`/`%l` plus trailing markers) collided with prose and the shell (`Pay Bob $3`, `$2` expansion), hid three directives from the `%` menu, and split the lexer. Line ownership keeps per-line `TerminalMarkers` semantics for bullets and template rows, so the ~20 downstream planners keep working unchanged. Retirement with rewrites (never silent aliases) follows the `p:` precedent and keeps the Mac's one-click fix working through the existing wire.

Rejected alternatives: keeping trailing markers as silent aliases, lifting the `$` teaching error so `Pay Bob $3` becomes prose (deferred as non-breaking), or a second `%` grammar for task directives.

**Evidence.** `research:202611/capture_percent_how_family/capture_percent_how_family.md`; `plan:202611/capture_percent_task_directives.md` §1–§3; bob-cli `98d476cc` (`feat(capture)!`, grammar 35) plus `6ddb94c9` (completion menus).

**Cost.** The `!` break ships once on the release train (`decisions:bob-cli-releases-ride-a-daily-train`): `GRAMMAR_REVISION` 35, retired `s:`/`z:`/`$`/`p:` spellings, and `p:` re-pointed from `$<N>` to `%p<N>`.

**Reopens when.** Bryan restores a trailing spelling, changes line ownership, or lifts the `$` teaching error.

Supersedes in part [[decisions:capture-sigils-say-where-what-how]]: this retires that record's directive list (`%c`, `%n`, `%t`, `%l` only) and replaces the trailing-marker dialect with line-owned `%s` / `%z` / `%p`.
