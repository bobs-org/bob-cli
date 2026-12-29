---
keyword: Question Reports Close With Their Question
summary: >-
  `bob ref create -R` applies `highlights.report_task_relation` (`closed after`) to
  question tasks under the same conditions as other tasks, so a question's report
  finishes with its question.
aliases:
  - question report links
  - question reports closed after
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** `bob-cli` (`bob ref create -R`), `chezmoi`
(`home/dot_config/bob/config.yml`), and the Bob vault.

**Claim.** `bob ref create -R` uses the configured `highlights.report_task_relation`
(`closed after`) for a [[glossary:question-task]] under the same conditions as for any
other task. Finishing the question through Bob finishes an eligible linked report
([[decisions:closed-after-links-close-the-waiting-task]]). All other fallbacks to a
plain link stay unchanged: an unset or blank setting, an invalid label, a
recurring-chain label, or a label that would close the reading task immediately. The
`question` hold for a question that is itself waiting on another task is unchanged
([[decisions:questions-file-before-done]]).

**Why.** Bryan asked for reports to link the same way whatever kind of task asked for
them. The earlier decision left questions out over concern that unread reports would
quietly leave the list as read: 6 of 11 question reports in the original vault audit were
still open when their question closed (versus 1 of 39 for ordinary work), and a
2026-12-29 check saw 15 of 26 open at close (11 closed later, 4 still open). Still,
"still open" does not mean unread, nothing technical required the exception, and the REF
group walks after REVIEW so reports can close with their asking task before review
([[decisions:ref-tasks-walk-after-review]]).

**Rejected alternatives.**

- **Keep the plain-link exception for question reports.** Keeps an inconsistency
  between question tasks and ordinary tasks and leaves question reports open in REF
  after their question closes.

**Cost.** A report that has not been read yet closes with its question and shows as
read until it is reopened; Bob's close notice names waiting reports it closed, and a
reopened report stays open.

**Reopens when.** Bryan keeps reopening reports that closed this way (for example, to
consider holding back reports marked Next).

**Evidence.** Approved plan `plan:202612/question_reports_close_after.md` (bead
`bob-cli-1am`, reviewer decision `memory_records = yes`); earlier research
`research:202612/closed_after_links/closed_after_links__final.md`;
`docs/highlights-create.md`, `docs/task-relations.md` §8 and §25, and
`docs/questions.md`.

Partly supersedes [[decisions:closed-after-links-close-the-waiting-task]] (the
question-report exception in clause 5 and its rejected alternative) and
[[decisions:ref-tasks-walk-after-review]] (the remark that question reports keep plain
links).
