---
keyword: Capacity Pacing Picks At Capture
summary: >-
  For `%sase:auto`, bob picks the machine once, when the capture is saved, and writes its
  real name; room comes before percentage free, and the queue counts only when all are
  full.
aliases:
  - capacity pacing record
  - auto machine pick
metadata:
  status: superseded-in-part
  decided: 2026-12-31
  superseded_by: decisions/waiting-agents-pick-late
---

**Applies to.** `%sase:auto` wherever bob reads it: previews and saves in `bob capture`,
the shortcuts and menu row that offer it, Bob Mac Capture, and the `auto` line in
`bob agents capacity`.

**Claim.**

1. **bob picks once, at save time, and writes a real name.** The note gets
   `sase @<machine>`, never `@auto`. A preview shows the likely pick, and the save picks
   again. A saved task moves only when `%sase:auto` is typed for it again.
2. **Room comes before percentage.** Among allowed machines with room for one more
   agent, the largest share of capacity free wins.
3. **The queue counts only when all are full.** Then the shortest line for the machine's
   size wins.
4. **It falls back visibly.** With no usable reading, a save goes to the default machine,
   or the first allowed one when the default is excluded, and says that capacity could
   not be checked. Being offline never blocks a capture.

Pacing is off until `agents.capacity_pacing` is true, and a row with
`capacity_pacing: false` is never picked. Typing a machine's name still works.

**Why.** Bryan asked for bob to put a new task on the machine with the most capacity
free. Readers of a saved task already understand a machine's name. Rejected
alternatives:

- **Keep `@auto` in the note and pick at dispatch.** Every tool that reads recipes would
  have to learn a new word, and no machine would own the request until one picked it.
- **Highest percentage free alone.** 0.75 free of 2 beats 1 free of 4 on percentage, but
  only the second can start an agent.
- **Count the queue always.** Queued agents are often held by their own lower limits
  while units sit free, and SASE starts a later agent that fits.
- **Refuse the capture when capacity is unknown.** A task would be lost, or typed again,
  because a network was down.

**Cost.** The pick is as old as the reading, up to three minutes, so quick captures can
pile onto one machine. A save with no usable reading may wait about five seconds for the
gateways. A draft without `#agent` still gets a machine when it is saved. Low disk space
is not considered.

**Reopens when.** Quick captures keep piling onto one machine, most agents stop weighing
one unit, SASE offers its own placement across machines, or Bryan wants a saved task to
move by itself.

**Evidence.** `plan:202612/capacity_pacing.md` with its reviewer answer
`pacing_record = yes`;
`research:202612/capacity_pacing_auto_machine/capacity_pacing_auto_machine__final.md`;
the "Capacity pacing" section of `docs/agents.md`; `src/native/agents/capacity/pick.rs`;
bob-cli `297697a65`, `3cf41341a`, and `be56bf2f3`, bob-mac-capture `af4d54a7`.

This departs from clause 3 of [[decisions:capacity-glance-shows-room]], and only for
`%sase:auto`. Readings come from [[decisions:bob-reads-capacity-from-the-gateway]],
[[decisions:mac-capture-is-a-thin-client]] still has bob write the words, and
[[decisions:machine-owns-agent-request]] still decides where a named task runs.

Superseded in part: clause 1, for waiting tasks only. A tagged task that can't start yet
keeps `@auto` and gets its machine later; see [[decisions:waiting-agents-pick-late]].
