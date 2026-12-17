---
summary: "%o writes canonical #off onto the new task its line creates."
metadata:
  status: superseded-in-part
  superseded_by:
    - decisions:capture-percent-o-tags-tasks
    - decisions:capture-tags-existing-tasks
---

*Accepted · project*

aka capture percent o, off-clock directive

**Applies to.** bob-cli capture and Bob Mac Capture.

**Claim.** `%o` is a line-owned task directive that writes canonical `#off` after the new task's text, byte-identical to a typed trailing `#off`. It is new-task only. It refuses with an existing clock tag on its line. It adds no clock rule.

**Why.** One `%` menu teaches every "how" answer, while the free edge clock tags keep working.

Rejected alternatives: a field instead of the tag; writing a deprecated alias; adding the tag to existing tasks.

**Cost.** Grammar 37 and the `%o` refusal matrix.

**Reopens when.** Capture should edit clock tags on existing tasks, or `%o` should set note defaults.

**Evidence.** `plan:202611/capture_offclock_directive.md`; bob-cli `%o` off-clock implementation.

Superseded in part by [[decisions:capture-percent-o-tags-tasks]]: bare `%o` writing `#off` is retired — `%o:off` writes it now (grammar 50). The new-task-only and existing-clock-tag clauses stand.

Superseded in part by [[decisions:capture-tags-existing-tasks]]: the new-task-only restriction no longer covers an explicit, marker-only `@route+id %o:<tag>` edit of one open existing task; a conflicting stored clock tag still refuses.
