---
keyword: Lane Sections Follow The Lanes
summary: >-
  With `plan.split_lane_sections` on, area and project notes keep Review, In Progress, and
  Next tasks under separate headings; only a task's place is stored, and an agent Bob
  cannot read never moves it out of Review.
aliases:
  - split lane sections
  - three lane sections
  - split_lane_sections
metadata:
  status: accepted
  decided: 2026-12-25
---

**Applies to.** Every writer that groups a `Tasks` section: bob-cli reconcile, capture,
the task commands, and imports; the bob-ledger-tools task settle. Also `bob vault-sync`
and the task-status-cycler open-line keys, which read the headings.

**Claim.**

1. **One heading per lane.** In the split layout, started tasks sit under `Review`,
   `In Progress`, and `Next`, in that order, before `Blocked` and `Done & Canceled`.
   Authored topics keep their tasks and get the same groups one level deeper.
2. **Only the task's place is stored.** The line stays `[/]`, with no tag or field. The
   section is a snapshot, like the badge counts beside it, and catches up when Bob next
   groups the note. An agent's return alone triggers no editor write.
3. **Stay put when Bob cannot tell.** If a linked agent note is missing, damaged, or not
   indexed yet, a task under Review stays there; any other `[/]` goes to In Progress. The
   live walk and badge still use live facts.
4. **The switch has three states.** `plan.split_lane_sections: true` splits, `false`
   joins, and unset keeps the layout each container has. An invalid or unreadable switch
   never converts anything. `bob vault-sync` always keeps.
5. **Every writer understands both layouts before any writer converts.** Never let one
   writer force split while another forces joined. To go back, remove the key, confirm
   that every writer keeps, and only then set `false`.

**Why.** Bryan asked for Next, In Progress, and Review tasks to have their own H3 sections
in area and project files. Rejected alternatives:

- **Headings drawn only by the plugin.** He asked for the sections in the files, and a
  drawn heading is not in the file.
- **Switching without a check.** An older bob reads `### Review` as an authored topic. It
  can leave the six-chip row behind as prose and nest a second set of groups inside the
  new headings.

**Cost.** A section can lag the badge until the next reconcile. The layout of a note now
depends on its linked agent notes and the config, so writers must check both again just
before they write. Two engines must stay equal; shared settle vectors pin them. The new
titles are reserved under a `Tasks` heading.

Evidence: approved plan `plan:202612/better_review_lane.md` (epic `bob-cli-16k.1`);
bob-cli `77eacbfde` and `263377a62`; bob-plugins `298b48a2`; "One section or three" in
`docs/task-status-hooks.md`; `tests/fixtures/task_settle/vectors.json`.

**Reopens when.** The split layout becomes the default and the switch can go, or a lagging
section misleads Bryan.

Partly supersedes [[decisions:review-is-read-from-the-agent]]: "nothing is stored" no
longer covers a task's section. Still no checkbox, tag, or field marks REVIEW.
