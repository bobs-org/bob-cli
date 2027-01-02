---
keyword: Capture Notes Nest At Any Depth
summary: >-
  A capture bullet may sit at most one level below the bullet above it, at any depth,
  wherever capture files notes; hosts that give levels a meaning keep their own depth.
aliases:
  - capture note depth
  - deep note bullets
  - third-level bullet
metadata:
  status: accepted
  decided: 2027-01-01
origin: requested
scope: project
---

**Applies to.** bob-cli capture, and Bob Mac Capture as its thin client.

**Claim.** A capture bullet may sit at most one level below the bullet above it, at any
depth, wherever capture files notes: new and existing tasks, task lists, new project
notes, section notes, Pomodoro notes, and notebook notes. Each level is two more spaces. A
skipped level is refused, and a placeholder is never a parent. Records, Work Logs,
question answers, `- #Section` groups, and notebook creation give each level a fixed
meaning, so they keep their own depth. What a checkbox means does not change with depth.

**Why.** The draft should read like the block it writes, and vault notes already nest
deeper than two levels. The old cap let bullets pass two levels only beneath a requirement,
which refused ordinary notes. It also dropped text: a third-level `%c` or `%p1` previewed
as fine and then wrote nothing. Rejected alternatives:

- **A cap of three levels.** It only moves the wall.
- **Deeper bullets only under existing tasks.** The same bullets would then work on one
  route and fail on the next.

**Cost.** A bullet indented too far by accident under a deep note now files where it was
typed, when two levels used to refuse it. Six hosts nest freely and five do not, so the
fixed-depth ones must keep saying so in their own error text.

**Reopens when.** A fixed-depth host gains somewhere to put a deeper bullet, or a reader
of captured notes cannot handle deep nesting.

**Evidence.** `plan:202701/capture_deeper_note_bullets.md` with its reviewer answer
`depth_record = yes`; bead `bob-cli-1bv`; grammar 70; "Authored sub-bullets" in
`docs/capture.md`.

Supersedes in part [[decisions:capture-bullets-mirror-the-task-block]] (the two-level
authored grammar). It leaves [[decisions:task-reqs-are-met-with-their-task]] and
[[decisions:capture-clip-is-line-owned]] as they are.
