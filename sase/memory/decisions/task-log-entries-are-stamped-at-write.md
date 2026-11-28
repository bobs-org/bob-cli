---
keyword: Task Log Entries Are Stamped At Write
aliases:
  - stamped task logs
  - task log stamps
summary:
  "Every new Work, Schedule, Rotten, Cancel, and Reopen Log entry leads with a
  YYYY-MM-DD HH:MM stamp of the minute it was written; one gesture shares one
  stamp across all of its logs, and legacy date-only entries stay valid."
metadata:
  status: accepted
  decided: 2026-11-28
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and the vault.

**Claim.** Every Work, Schedule, Rotten, Cancel, and Reopen Log entry leads
with a `YYYY-MM-DD HH:MM` stamp of its write instant. A Schedule Log entry's
italic lead is `STAMP · TRANSITION`, where TRANSITION is the legacy text
(`FROM → TO`, or `TO` when there was no previous value); with no schedule
value the lead is just the stamp. A Reopen Log entry's stamp is the minute
`bob gmail sync` writes the entry, while the card alias keeps showing the
message's arrival minute. One gesture uses one stamp across all of its logs
(a decay Step writes Rotten + Schedule, a decay Drop writes Rotten + Cancel,
Ctrl+Shift+P writes Schedule + Work, one `bob capture` or `bob task reroll`
run, one gmail or gcal sync run). Field dates (`[cancelled::]`,
`[scheduled::]`, `[fresh::]`, Schedule transition dates, keep and decay
counts) stay dates from their current sources; only the log stamp is new.
Writers are strict (they emit only the stamped and legacy forms and reject a
date-only stamp argument); readers are tolerant (they accept exactly the
stamped and legacy forms and reject one-digit hours, seconds, `T`, and
offsets). Legacy date-only entries are never backfilled, rewritten, or
flagged.

**Why.** Bryan's request in this epic's prompt that every task log's
sub-bullets use a datetime, as the Work Log already does, and the Work Log
precedent (`plan:202611/work_log_timestamps.md`).

Evidence: `plan:202611/task_log_datetime_stamps.md`; epic `bob-cli-rv`.

Rejected alternatives:

- **Keeping the other logs day-only** (that plan's semantic 8).
- **Seconds or offsets in the stamp.** Truncated minutes only.
- **Backfilling legacy entries.** History stays as written.
- **The unchosen Schedule layout** (the stamp alone as the lead with the
  transition moved into the body).

**Cost.** Wider rows, and a mixed history of stamped and date-only entries.

**Reopens when.** Minute precision proves noise in recall or reviews.

Links [[decisions/rotten-keeps-are-logged]],
[[decisions/next-keeps-ask-an-optional-rotten-reason]],
[[decisions/task-decay-is-one-ladder]], [[glossary:rotten-log]],
[[glossary:schedule-log]], [[glossary:work-log]].
