# task_recur rule vectors

Golden vectors pinning Bob's recurrence engine to Tasks 8.7.0's date math.

- `rule_vectors.json` (`schema_version: 1`) is the contract. `cases.json`
  holds the Bob-authored inputs: the rule, the occurrence dates, and the
  gesture day. Every expected date in `rule_vectors.json` was computed by
  Tasks 8.7.0's own `Recurrence.fromText` + `next()`, never hand-authored.
- `generator/` runs the computation. `driver.ts` is bundled with esbuild
  against the real `src/Task/Recurrence.ts` and `src/Task/Occurrence.ts`
  from the obsidian-tasks checkout (tag verified before every run); the
  only stand-ins are `stubs/datetime.ts` (day-granularity comparison —
  probe inputs are all valid dates) and `stubs/settings.ts`
  (`removeScheduledDateOnRecurrence: false`, matching the installed vault
  settings). The run timezone is `America/New_York` and is recorded in the
  output.
- `spawn_vectors.json` (`schema_version: 1`) pins the close planner's spawn line,
  routing summary, chain scope, refusal kinds, and key postimage fragments. It covers
  Done, Skip, and Stop, checklist and record rows, moved recipe roles, retained notes
  and logs, a warning row that is no kept note, a reset copy without row IDs (LF and CRLF),
  a note with no final newline, date advancement, occurrence IDs, all `recur.auto_link` values, and
  planner refusals. The Rust planner test reads the same file that bob-plugins copies.
- `lifecycle_vectors.json` (`schema_version: 1`) pins `plan_reopen_reversal`: a
  pristine spawn is removed and its recipe returned in one write, an edited spawn
  is left alone, an unlinked pair whose description no longer matches is not
  guessed, and Stop has no spawn to reverse. The Rust planner test reads the same
  file that bob-plugins copies.
- Regenerate with:
  `TZ=America/New_York node tests/fixtures/task_recur/generator/generate.mjs --tasks <obsidian-tasks@8.7.0>`
  (needs node plus network for the pinned `rrule`/`moment`/`esbuild`
  install into a temp dir; the checked-in vectors file is the result).
- Case kinds: `next` (one close), `upcoming` (the next `n` runs),
  `fast_forward` (first run strictly after `day`), `refusal`. Refusal
  expectations are Bob-owned grammar: `unsupported` means Bob refuses the
  rule by name, `undated` means the rule parsed but the task carries no
  reference date. Cases where Tasks itself would still compute a date carry
  a `tasks_note` saying so — Bob is deliberately stricter there.
- The shorthand grammar and the `describe` labels are Bob-owned too and are
  pinned by hand-authored unit tests in `src/native/task_recur/tests.rs`,
  not by this file.
- bob-plugins keeps byte copies of the recurrence vector files; a copy test fails
  the moment they drift.
