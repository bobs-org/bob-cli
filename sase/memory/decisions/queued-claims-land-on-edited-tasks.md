---
keyword: Queued Claims Land On Edited Tasks
summary: >-
  A queued claim goes onto its task as it is by then, whatever was edited; anchors and
  refusals are still held when the task asks for something else.
aliases:
  - claim_task v2 decision
  - claims do not compare text
metadata:
  status: accepted
  decided: 2026-12-25
---

**Applies to.** The note queue in bob-cli: `claim_task`, `anchor_task`, and `refuse_task`, as
servers queue them and the enrolled machine makes them.

**Claim.**

1. **A version 2 claim does not compare the task's text.** It adds its link, lane, and pickup
   row to the task as it is now. Every edited word stays, and nothing is asked.
2. **It keeps every other check.** The block ID is unique. The task is open and still belongs to
   that server. No other agent was linked meanwhile. The agent note is about this request. If
   one fails, the claim is held as a conflict.
3. **Anchors and refusals stay strict.** Either is held when the task asks for something else.
4. **The version follows the enrolled machine.** A server queues the newest version that machine
   can make, and never writes directly because of an old Bob there. Version 1 still compares the
   text. Both versions share one event ID, so a retry after an update queues nothing new.

**Why.** The server cannot see an edit that is still on the Mac, so a claim often arrives at a
task that has changed, and a faster start makes that more likely. The agent is already running
by then, and [[decisions:task-text-stays-live-on-its-bead]] brings it the edit, so there is
nothing to ask. An anchor gives a task its first block ID. Until then its text is all that tells
it from an equal task, and a wrong guess would link the agent to the wrong one. A refusal
answers what the task asked for, and an edit may be the fix. Rejected alternatives:

- **Keep holding edited tasks.** Each late edit would become a red conflict about a link.
- **Skip the claim on an edited task.** The server learns of the edit only after it has claimed.
- **Relax anchors too,** or **create block IDs on the Mac.** 58 of 61 tasks already had one.
- **Change version 1 in place.** An older Bob would read the same record differently.

**Cost.** The enrolled machine has two versions to make, and what a claim recorded as the task's
text may no longer be there. So sync recognizes a claim by its link and pickup row.

**Reopens when.** A claim lands on a task that Bryan had turned into something else, or live
updates are switched off for good.

Evidence: `research:202612/bob_task_live_updates/bob_task_live_updates__final.md` "Conflicts";
approved plan `plan:202612/bob_task_live_updates.md` (epic `bob-cli-16u.1`,
`claim_record = yes`); bob-cli `6dead4faf`; `docs/vault-git-sync.md` "Queue records";
`src/native/note_queue/dispatch.rs`; `tests/cli/agents_queue.rs`.

Refines [[decisions:servers-queue-note-writes]]: a claim on an edited task is a change that can be
made safely. Everything else in that record stands.
