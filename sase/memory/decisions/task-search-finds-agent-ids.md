---
keyword: Task Search Finds Agent IDs
summary: Every task search matches agent IDs independently of the title, ranks them by the same rules, and keeps the winning ID visible.
metadata:
  status: accepted
---

**Applies to.** Task searches in bob-cli, the Obsidian plugins and Bob Mac Capture.

**Claim.** Every task picker searches the task's agent IDs as a separate field.
Bob supplies `agent_ids` on searchable task rows. The plugins derive the same list
for rows they build locally. The list includes the links on the task and the agent
notes that name it, so an earlier run can still find its task after the link has
left the title. Finding a logged run leaves it inert
([[decisions:agent-log-keeps-earlier-runs]]).

All three engines follow the rank in `docs/agents.md#agent-id-rank`. Within the
eligible rows, a full ID, its suffixed forms and a prefix reaching its number take
precedence over ordinary text matches. Every term must match. When an ID wins a
term, the row keeps the strongest winning ID visible beside the title, even when
the title truncates. A match never changes scope
([[decisions:task-pickers-toggle-closed-with-cmd-x]]).

**Why.** Searching for `sase-281` missed a live task because its agent link fell
past the first 256 characters. Raising the title limit alone still misses links
stripped for display, runs filed in the [[glossary:agent-log]] and a different
`for_bead`. Fuzzy title matching can also put an unrelated task ahead of the exact
bead. Keeping IDs separate lets titles and agent marks change without breaking
search and lets the row show why it matched.

**Cost.** Rust, JavaScript and Swift each implement the rank. All three run the
same vectors to catch drift.

**Reopens when.** One engine ranks task results for all clients.

**Evidence.** `plan:202612/bead_task_search.md` (approved `record_agent_ids`),
bob-cli `3e40f4ec4`, bob-plugins `441694a1`, bob-mac-capture `2a588094`,
`docs/agents.md#find-task` and `tests/fixtures/task_agent_ids/vectors.json`.
