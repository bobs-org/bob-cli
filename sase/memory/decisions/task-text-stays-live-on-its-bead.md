---
keyword: Task Text Stays Live On Its Bead
summary: >-
  While a run works, every change to what its Bob task asks for replaces the text on the
  bead and reminds the agent once; lanes, dates, logs, and links do not.
aliases:
  - live updates decision
  - which task edits reach the bead
metadata:
  status: accepted
  decided: 2026-12-25
---

**Applies to.** sase-bob's `updates` stage and its short lane; the `task_changes_*` keys that
bob-cli stores on agent notes; the pencil on agent chips in bob-plugins.

**Claim.**

1. **What the task asks for reaches the bead.** From the draft until the run returns, the
   machine that owns the request keeps the bead's Bob Task text equal to the task:

   | Bryan changes | Bead text | Agent reminded |
   | --- | --- | --- |
   | Title, requirements, notes, checklists, code, subtasks | yes | yes |
   | A picture or file | yes, uploaded as at dispatch | yes |
   | Task marked done | no | once, and never stopped |
   | Task canceled | no | its agents are stopped |
   | Due date, priority, schedule, tags, the note it lives in | with the next real change | no |
   | A note signed by one of the bead's own agents | yes | no |
   | Logs, agent links, block ID, a question's answer | never | no |
   | A link to another task | through the hourly check for late links | no |
   | `agent_instructions` on a parent note | no | no |

2. **The bead is the memory.** The bridge compares the task with the text on the bead. Its
   ledger keeps digests, times, and counts, never vault text.
3. **One commit, one reminder.** The new text and a note with the differences go in together.
   Before the launch there is no note. The open epic that a plan became gets the same note.
4. **Every write repeats the privacy checks of a dispatch.** If one fails, the bead stays as it
   is and the agent note says why, as a code. A public bead needs no new approval.
5. **A returned run is finished.** What it did not read is counted once as missed. Later edits
   belong to the next run. A changed `sase` block also waits for the next run.

**Why.** 15 of 72 dispatched tasks changed while their agent was running, and none of those
changes reached the bead. The other changes stay out because Bob itself edits lanes, logs, and
freshness, and an agent that is stopped for those learns to skim. Rejected alternatives:

- **Replace the text without a note.** The agent would only read "task type fields edited".
- **Send changed parent instructions.** One edit to an area note would stop every agent under it.
- **Let the agent read the live task with `bob query`.** It depends on the agent remembering, and
  the bead stays wrong for everyone else.
- **Ask before each update of a public bead.** 71 of 76 beads were public.
- **Fail a run that ignores a change.** SASE logs this for now. That log should be read first.

**Cost.** A line that was sent to a public bead stays in its Git history after Bryan removes it.
A new kind of row in a task needs a place in this table, and a changed renderer needs a new
`RENDERER_VERSION`, or every bead looks edited.

**Reopens when.** Agents skim the notes because too many are about nothing, private text reaches
a bead, or the log shows agents that finish without reading a change.

Evidence: `research:202612/bob_task_live_updates/bob_task_live_updates__final.md`; approved plan
`plan:202612/bob_task_live_updates.md` (epic `bob-cli-16u.1`, `edits_record = yes`,
`public_updates = yes`, `done_reminds = yes`, `fail_ignored = no`); sase-bob `b9adde4`,
`ad88d43`, and `880bed8`; sase `8c7b76c3d3`; bob-cli `ba39a3ba3`; "Live updates"
in sase-bob's dispatch documentation, and its `tests/e2e/test_real_sase_live.py`.

Follows [[decisions:machine-owns-agent-request]] for who may write, and
[[decisions:review-is-read-from-the-agent]] for when a run has returned.
