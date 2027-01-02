---
keyword: Capacity Pacing
aliases:
  - "auto machine"
  - "%sase:auto"
summary: Letting Bob choose a new task's machine by how much of each machine is free.
origin: requested
scope: project
---

Letting Bob choose a new task's [[machine]] by how much of each machine is free.

In [[capture]], `%sase:auto` compares the machines that allow automatic work. Among
those with room for one more agent, Bob picks the one with the highest percentage of
its capacity free. If all are full, it picks the shortest line for the machine's size.
Earlier agents in the same draft count against their machines. If it can't check any of
them, it uses the default machine, or the first allowed one when the default is kept
out, and says so. Bob then writes the machine's name into the [[sase-block]]
(`sase @<machine>`). It chooses once, and the task never moves by itself after that. A
task that can start now gets its machine when the capture is saved. With
`agents.capacity_pacing_waits` on, a `#agent` task that is Blocked or waits for another
task keeps `sase @auto`, and the default machine chooses once nothing holds it.

`agents.capacity_pacing` turns pacing on. `capacity_pacing: false` on a machine's row keeps
that machine out, though you can still name it.

Not SASE's usage pacing, which picks a _model_ from spare weekly allowance. Not a
queue: SASE still decides when the agent starts.
