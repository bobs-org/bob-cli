---
keyword: Waiting Agents Pick Late
summary: >-
  A `#agent` task that can't start yet keeps `sase @auto`, and the default machine picks
  its machine once nothing holds it.
aliases:
  - late machine pick
  - sase @auto
metadata:
  status: accepted
  decided: 2027-01-01
---

**Applies to.** `%sase:auto` on a task tagged `#agent`, in `bob capture`, `bob agents
requests`, `bob agents place`, sase-bob's intake, and the Obsidian machine pills.

**Claim.**

1. **Bob picks when the agent can start.** If that is now, it picks as the task is
   saved. A task that waits for an unfinished task, or is Blocked, is saved as
   `sase @auto`.
2. **Only the default machine picks.** Once nothing holds the task, sase-bob there calls
   `bob agents place`, which writes a real name. The task then launches by the normal
   path. Nothing ever launches on `@auto`.
3. **"Can start" means that nothing holds the agent**, not that the other task is
   closed. An agent that ended `done` releases the tasks that start after it. An open
   TODO holds neither the pick nor the launch.
4. **A name Bryan types wins**, even while a pick is queued for the Mac.

`agents.capacity_pacing_waits` turns it on, and needs `agents.capacity_pacing`. With it
off, captures name a machine at once, and tasks that say `@auto` still get one. A draft
without `#agent` still gets its machine on save.

**Why.** A waiting agent may start hours after it is saved, so a pick made at save time
is stale, and counts against machines that ready tasks could use. Keeping `@auto` was
rejected before because every reader would have to learn the word and nobody would own
the request. Now the readers learned it first, and the default machine owns it. Rejected
alternatives:

- **Pick when the other task is closed.** In four of five cases it was closed 1.6 to
  35.9 hours after its agent finished.
- **Let any server pick.** Two servers could choose differently, and both launch.
- **Keep picking at save time.** The machine picked then was full while the other had
  room only about 1% of the time, so the gain is an honest preview, not speed.

**Cost.** A released agent starts up to about two minutes later, while the name settles
and syncs. While the default machine is down, waiting tasks get no machine.

**Reopens when.** The late start gets in the way, the default machine is often down, or
SASE offers its own placement across machines.

**Evidence.** `plan:202701/waiting_agents_pick_late.md` with its reviewer answers
`blocked_too = yes`, `partial_starts_next = no` and `pick_record = yes`;
`research:202701/starts_after_deferred_machine_pick/starts_after_deferred_machine_pick__final.md`;
`docs/agents.md` ("Capacity pacing" and "Placing a waiting task"); bob-cli `f55191d26`,
`a616bfe0b` and `4522f1d88`, sase-bob `0ffb63e`.

This replaces clause 1 of [[decisions:capacity-pacing-picks-at-capture]] for waiting
tasks only; its other clauses still decide which machine wins. What holds an agent comes
from [[decisions:agents-wait-on-their-tag]], ownership from
[[decisions:machine-owns-agent-request]], and the queued name from
[[decisions:servers-queue-note-writes]].
