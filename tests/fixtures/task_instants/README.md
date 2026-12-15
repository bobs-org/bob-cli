# Task-instant vectors

`vectors.json` is the single source of truth for the `created_at` /
`closed_at` minute-companion contract in `docs/task-instants.md`. bob-cli
runs every case in `src/native/task_instants/tests.rs`. bob-plugins copies
the file byte for byte for its JavaScript twin; a behavior change edits
bob-cli first.

## Shape

- `schema_version`: currently `1`.
- `cases[]`: each has an `id` and an `op`, plus:
  - `resolve` (`TI*`): `input` line and `expect`
    `{created: {date, minute|null}|null, closed: {status, date, minute|null}|null, issues: [{key, code}]}`.
    `status` is `done` or `cancelled`; `issues` list `created_at` first,
    then `closed_at`.
  - `minute` (`TM*`): `input` string and `expect`, the canonical
    `YYYY-MM-DDTHH:MM` string or `null`.
  - `place` (`TP*`): `key`, `minute`, `input`, and `expect`
    `{line, refused: code|null}`. A refusal returns the input unchanged.
    `changed` is true exactly when `expect.line` differs from `input`.
  - `remove` (`TR*`): `key`, `input`, and `expect`, the output line.

## Coverage

- Resolve, valid: the created pair with a trailing `^id`; done with both
  companions; cancelled with `closed_at` and no created minute; legacy open
  and done lines; midnight `T00:00`; the stale-host order
  `[created_at::] [fresh::] [created::]`; a spaced `[created:: …]` partner;
  the `(created_at:: …)` paren form; a zero-space `[created_at::…]`; quoted
  and tab-indented lines; `[X]` done; a closed recurring occurrence.
- Resolve, issues: a duplicate `created_at`; a missing, duplicated
  (bracket plus paren), or other-day partner (`task_time_mismatch`); a
  companion inside the suffix, detached in the description, after a
  trailing `^id`, on a line with no suffix, on a plain bullet, and on a
  non-`#task` checkbox (`task_time_misplaced`); `created_at` beside
  `[repeat::]` (`task_time_on_recurring`); `closed_at` on `[ ]`
  (`closed_at_on_open_task`); `[x]` with only `cancelled` and `[-]` with an
  other-day `cancelled` (`task_time_mismatch`); malformed values (space for
  `T`, seconds, one-digit hour, `T24:00`, `2026-02-30`, lowercase `t`,
  `Created_at` key case, a space before `::`, mismatched brackets); a
  companion inside inline code (ignored, no issue); both keys bad at once.
- Minute: `T19:15`, `T00:00`, and a leap day are canonical; a space
  separator, seconds, `T7:15`, `T24:00`, `T19:60`, `2026-02-29`, lowercase
  `t`, a `Z` or `-05:00` suffix, leading or trailing spaces, and a bare date
  are `null`.
- Place: `created_at` on a capture line; after `[fresh::]` (a `%f` birth);
  `closed_at` on a done line, left of `created_at`; replacing a `closed_at`;
  a stale order normalized to
  `[fresh::] [closed_at::] [created_at::] [created::] [completion::]`;
  moving a companion out of the suffix; a cancelled line; a closed recurring
  occurrence (before `[repeat::]`); `[type:: X]` staying left; midnight; an
  already-placed line (no change); refusals for a recurring line, an open
  line's `closed_at`, an other-day partner, a non-`#task` line, a line with
  no suffix, and `[x]` without `completion`.
- Remove: `closed_at` from a reopened line; a no-op; adjacent duplicates
  with their whitespace collapsed to one space; a companion at the end of
  the line; a companion inside inline code (untouched).
