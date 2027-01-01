---
keyword: Capacity Glance Shows Room
summary: >-
  A machine's glance number is how many default agents it could start now, not its usage;
  a reading that cannot be trusted shows `–` or `!`, never room and never zero.
aliases:
  - machine room
  - free agent room
  - machine capacity
metadata:
  status: superseded-in-part
  decided: 2026-12-28
  superseded_by:
    - decisions:capacity-stays-out-of-the-footer
    - decisions:capacity-pacing-picks-at-capture
---

**Applies to.** Every place that shows a machine's capacity: `bob agents capacity`, the
`%sase:` machine menu, Bob Mac Capture's menu bar item and menu rows, the Obsidian footer
item, and the Task Card's Agent stage.

**Claim.**

1. **The number is room.** It is the whole number of default agents that fit on that
   machine now. Usage (`6.25 of 8 in use`) and queued work are the detail behind it, on
   hover and click.
2. **An untrusted number is not a number.** From three minutes after the reading, or with
   no answer at all, a machine shows `–`. It shows `!` when SASE's own count is invalid. A
   client makes that switch by itself, even when bob has stopped answering.
3. **Room informs and never decides.** No client refuses a launch, reorders machines, or
   changes the default machine because one looks full.
4. **bob writes the words.** Clients draw the `glance`, `tone`, `headline`, `detail`, and
   `note` that bob sends, and its `stale` form when the reading expires.

**Why.** Bryan asked for the current capacity of each machine, to choose where the next
agent goes. One digit answers "can I send one there?". A machine that stopped answering
must not go on advertising room. Rejected alternatives:

- **Usage over limit (`6.25/8`).** Usage is often a fraction. In the research mockup three
  machines took 142 to 154 points that way, against 77 for digits.
- **Free units with one decimal (`1.7`).** It shows room for small swarm agents, but it is
  wider, and a sliver of color in the gauge already hints at less than one.
- **A dot after the number when work is queued.** Hover and click already say it.

**Cost.** Lighter agents may still start on a machine that shows `0`, and heavier ones may
queue on one that shows `1`. A task that was just sent is not counted until a dispatcher
claims it, usually within a minute.

**Reopens when.** Most launches stop weighing one unit, Bryan keeps opening the detail to
learn what the digit hides, or bob starts choosing the machine itself.

**Evidence.** `plan:202612/machine_capacity_glance.md` with its reviewer answers
`glance = room` and `record_decisions = yes`; epic `bob-cli-19n.1`;
`research:202612/machine_capacity_at_a_glance/machine_capacity_at_a_glance__final.md`;
the "Capacity" section of `docs/agents.md`; bob-cli `da31297bd` and `e1c2fae23`,
bob-mac-capture `0be6f3cf` and `f197abb1`, bob-plugins `36f40096` and `e58ba042`.

Where the numbers come from is [[decisions:bob-reads-capacity-from-the-gateway]]. It
follows [[decisions:mac-capture-is-a-thin-client]], and
[[decisions:machine-owns-agent-request]] still decides where a task runs.
[[decisions:task-card-agent-stage]] keeps `Enter` as the only launch.

Only the Obsidian footer item is retired; see
[[decisions:capacity-stays-out-of-the-footer]].

Clause 3, "Room informs and never decides", no longer holds for `%sase:auto` alone; see
[[decisions:capacity-pacing-picks-at-capture]].
